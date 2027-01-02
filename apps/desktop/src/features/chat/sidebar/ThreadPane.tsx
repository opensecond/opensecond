import { Suspense, lazy, useEffect, useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode } from "react";
import { isMissingRoute } from "@/api/client.ts";
import type {
  ChatFile,
  ChatMsg,
  CloudVmSnapshot,
  DelegationGroupBlock,
  DelegationGroupSummary,
  IncidentReportBlock,
  Issue,
  QueuedMessage,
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
} from "@/design-system/index.ts";
import { copyToClipboard } from "@/features/phase3Data.ts";
import { BROWSER_PAGE_ROUTE_ID, isBrowserPluginEnabled, navigateToBrowserRoute } from "@/plugins/browser/index.ts";
import { isCloudVmPluginEnabled } from "@/plugins/cloudVm/index.ts";
import { getDesktopKernel, getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import { tasksStateStore } from "@/plugins/tasks/tasksStateStore.ts";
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
import { canonicalThreadRef, isUnsupportedThreadRoute, sendToThread, tryThreadRoute } from "./sendToThread.ts";
import {
  planStepsToViews,
  threadDetailToTaskPage,
  type ChannelThreadItem,
  type ThreadDecisionView,
  type ThreadMessageView,
  type ThreadPlanStepView,
} from "./threadModel.ts";
import { hasOpenInlineDecision, isLegacyRecheckMessage } from "../decisionCards.ts";
import { buildOpsMenuDescriptor, formatOpsTime, getOpsReportReceiptBlock, hasIncidentReportBlock } from "../opsBlocks.ts";
import type { DesktopOpsOutboxEntry } from "../opsOutbox.ts";
import { collectThreadOutputs, fallbackCloudVmSnapshot, resolveDesktopLiveScreen } from "./threadPaneHelpers.ts";

const LazyOpsReportReceiptPill = lazy(() => import("../OpsReportReceiptPill.tsx").then((m) => ({ default: m.OpsReportReceiptPill })));

const LazyThreadOutputsPanel = lazy(() => import("./ThreadOutputsPanel.tsx").then((m) => ({ default: m.ThreadOutputsPanel })));
const LazyLiveScreenModal = lazy(() => import("@opensecond/ext-cloud-vm/desktop").then((m) => ({ default: m.LiveScreenModal })));
const LazyMessageBlocks = lazy(() => import("../MessageBlocks.tsx").then((m) => ({ default: m.MessageBlocks })));
const LazyAssignThreadPopover = lazy(() => import("./AssignThreadPopover.tsx").then((m) => ({ default: m.AssignThreadPopover })));
const LazyReportToOpsDialog = lazy(() => import("../ReportToOpsDialog.tsx").then((m) => ({ default: m.ReportToOpsDialog })));

const PANEL_CARD_CLS =
  "flex flex-col gap-3 rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/40 p-4";
const T_MUTED = "text-[var(--eh-text-muted)]";
const T_FAINT = "text-[var(--eh-text-faint)]";
const T_INK = "text-[var(--eh-text)]";
const B_SUBTLE = "border-[var(--eh-border-subtle)]";
const B_DEF = "border-[var(--eh-border)]";
const BG_RAISED = "bg-[var(--eh-surface-raised)]";
const BG_MAIN = "bg-[var(--eh-bg)]";
const HOVER_INK = "hover:text-[var(--eh-text)]";
const TC = "transition-colors";
const R_MD = "rounded-[var(--eh-radius-md)]";
const R_CARD = "rounded-[var(--eh-radius-card)]";
const FAINT_ICON_SM_CLS = `h-3.5 w-3.5 ${T_FAINT}`;
const STEP_ROW_CLS = "flex h-[31px] items-center gap-2.5 text-body";
const PLAN_FOLD_ROW_CLS = cn(STEP_ROW_CLS, `text-left ${T_FAINT} ${TC} hover:text-[var(--eh-text-muted)]`);
const CAP_MUTED_CLS = `text-caption font-semibold ${T_MUTED}`;
const INFO_ROW_CLS = `flex h-10 w-full items-center justify-between gap-2 text-left text-body ${T_INK} hover:opacity-80`;
const INFO_ROW_BORDER_CLS = `${INFO_ROW_CLS} border-b ${B_SUBTLE}`;
const STATUS_TEXT = {
  running: "is working",
  waiting: "needs your answer",
  done: "finished",
  failed: "is stuck",
  stopped: "was stopped",
  ready: "is ready",
} as const;
const run = (p: Promise<unknown>) => {
  p.catch(() => undefined);
};

function InfoNavRow({
  testId,
  label,
  value,
  border = true,
  onClick,
}: {
  testId: string;
  label: string;
  value?: ReactNode;
  border?: boolean;
  onClick: () => void;
}) {
  return (
    <button type="button" data-testid={testId} onClick={onClick} className={border ? INFO_ROW_BORDER_CLS : INFO_ROW_CLS}>
      <span>{label}</span>
      <span className={cn("inline-flex min-w-0 items-center gap-1 text-caption", T_MUTED)}>
        {value !== undefined && <span className="truncate">{value}</span>}
        <Icon name="chevron-right" className="h-3.5 w-3.5" />
      </span>
    </button>
  );
}

function useThreadOpsChrome(args: {
  message?: ThreadMessageView;
  canReport?: boolean;
  localOpsReport?: DesktopOpsOutboxEntry | null;
  serverUnreachable?: boolean;
  align: "start" | "end";
  onReport?: (msg: ThreadMessageView, opts?: { localEntry?: DesktopOpsOutboxEntry | null; previousReportId?: number | null }) => void;
  onRetryOpsReport?: (messageId: number) => void;
}) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const { message, canReport, localOpsReport, serverUnreachable, align, onReport, onRetryOpsReport } = args;
  const receipt = getOpsReportReceiptBlock(message?.blocks);
  const isIncident = hasIncidentReportBlock(message?.blocks);
  const opsDesc =
    canReport && onReport && message?.messageId && message.messageId > 0 && !isIncident
      ? buildOpsMenuDescriptor(receipt, localOpsReport)
      : null;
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
                run(
                  store
                    .getState()
                    .jumpToMessage(receipt.targetRoomId, receipt.reportMessageId)
                    .then((found) => {
                      if (!found) pushToast({ title: "The message was deleted", tone: "info" });
                    }),
                );
              } else if (opsDesc.kind === "report_again" && receipt) {
                onReport?.(message, { previousReportId: receipt.reportId });
              } else {
                onReport?.(message, { localEntry: localOpsReport });
              }
            },
          },
        ]
      : null;
  const receiptPill =
    (localOpsReport || receipt) && message ? (
      <Suspense fallback={null}>
        <LazyOpsReportReceiptPill
          receipt={receipt}
          localEntry={localOpsReport}
          serverUnreachable={serverUnreachable}
          align={align}
          onOpenReview={() => onReport?.(message, { localEntry: localOpsReport })}
          onRetryLocal={() => message.messageId && onRetryOpsReport?.(message.messageId)}
        />
      </Suspense>
    ) : null;
  const moreMenu =
    opsMenuItems && message ? (
      <div
        className={cn(
          align === "start" && "mt-0.5",
          "flex h-6 items-center opacity-0 transition-opacity duration-150 group-hover:opacity-100 focus-within:opacity-100",
        )}
      >
        <DropdownMenu
          align={align}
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
    ) : null;
  const wrap = (body: ReactNode) =>
    opsMenuItems ? (
      <ContextMenu items={() => opsMenuItems} aria-label="Message actions">
        {body}
      </ContextMenu>
    ) : (
      body
    );
  return { isIncident, receiptPill, moreMenu, wrap };
}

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

/** The plan inside a thread info popover. Its folds start fresh per thread when keyed by thread id. */
function InlinePlanBlock({ steps, onOpenExternal }: { steps: readonly ThreadPlanStepView[]; onOpenExternal: (url: string) => void }) {
  const [showEarlierDone, setShowEarlierDone] = useState(false);
  const [showUpcoming, setShowUpcoming] = useState(false);

  if (steps.length === 0) return null;

  const doneSteps = steps.filter((s) => s.state === "done" || s.state === "skipped");
  const activeStep = steps.find((s) => s.state === "doing") ?? null;
  const upcomingSteps = steps.filter((s) => s.state === "todo" || s.state === "blocked");
  const doneCount = doneSteps.length;
  const totalCount = steps.length;
  const progressPct = Math.min(100, Math.round((doneCount / totalCount) * 100));
  const foldEarlier = doneSteps.length > 3 && totalCount > 5 && !showEarlierDone;
  const hiddenDoneCount = foldEarlier ? doneSteps.length - 3 : 0;
  const visibleDoneSteps = foldEarlier ? doneSteps.slice(-3) : doneSteps;
  const foldUpcoming = upcomingSteps.length > 0 && totalCount > 5 && !showUpcoming;

  return (
    <div data-testid="inline-plan-expanded" aria-expanded={true} className="flex flex-col">
      <div className={`flex w-full items-center gap-[9px] text-body ${T_MUTED}`}>
        <Icon name="chevron-down" className={FAINT_ICON_SM_CLS} />
        <span>
          Plan ·{" "}
          <span className={`font-semibold tabular-nums ${T_INK}`}>
            {doneCount} of {totalCount} steps
          </span>
        </span>
        <span className="ml-1.5 block h-[3px] w-[110px] shrink-0 overflow-hidden rounded-full bg-[var(--eh-border)]">
          <span
            className="block h-full rounded-full bg-[var(--eh-text)] transition-[width] duration-300"
            style={{ width: `${Math.max(progressPct, doneCount > 0 ? 4 : 0)}%` }}
          />
        </span>
      </div>

      <div className={`mt-2 ml-[7px] grid border-l ${B_DEF} pl-[17px]`}>
        {hiddenDoneCount > 0 && (
          <button
            type="button"
            data-testid="inline-plan-earlier-toggle"
            onClick={() => setShowEarlierDone(true)}
            className={PLAN_FOLD_ROW_CLS}
          >
            <Icon name="chevron-right" className="h-3.5 w-3.5" />
            <span>
              {hiddenDoneCount} earlier {hiddenDoneCount === 1 ? "step" : "steps"} done
            </span>
          </button>
        )}

        {visibleDoneSteps.map((step) => (
          <div key={step.id} className={cn(STEP_ROW_CLS, T_MUTED)}>
            <Icon name="check" className="h-4 w-4 text-[var(--eh-success)]" />
            <span className="truncate">{step.title}</span>
            {step.linkLabel && step.linkUrl && (
              <button
                type="button"
                onClick={() => onOpenExternal(step.linkUrl!)}
                className={`ml-auto shrink-0 text-list ${T_FAINT} underline decoration-[var(--eh-border-heavy)] underline-offset-[3px] ${TC} ${HOVER_INK}`}
              >
                {step.linkLabel}
              </button>
            )}
          </div>
        ))}

        {activeStep && (
          <div className={cn(STEP_ROW_CLS, `font-medium ${T_INK}`)}>
            <svg viewBox="0 0 18 18" fill="none" aria-hidden="true" className={`h-4 w-4 shrink-0 ${T_INK}`}>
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
            <Icon name="chevron-right" className="h-3.5 w-3.5" />
            <span>
              {upcomingSteps.length} upcoming {upcomingSteps.length === 1 ? "step" : "steps"}
            </span>
          </button>
        )}

        {!foldUpcoming &&
          upcomingSteps.map((step) => (
            <div key={step.id} className={cn(STEP_ROW_CLS, T_FAINT)}>
              <Icon
                name={step.state === "blocked" ? "alert-circle" : "circle"}
                className={cn("h-4 w-4", step.state === "blocked" && "text-[var(--eh-warn)]")}
              />
              <span className="truncate">{step.title}</span>
            </div>
          ))}
      </div>
    </div>
  );
}

const TOOL_PREFIX_RE = /^(?:bash|read|write|edit|grep|glob|ls|search|fetch|websearch|webfetch|mcp__[^\s:]+|tool)\s*[:(]/i;
const PATH_RE = /(?:^|\s)(?:\/(?:home|Users|tmp|var|etc|opt|usr)\/|(?:crates|apps|packages|src)\/[A-Za-z0-9._-]+\/)/;

function resolveThreadLiveLine(input: { doing?: string | null; planStep?: string | null; starting?: boolean }): string {
  for (const raw of [input.doing, input.planStep]) {
    const clean = (raw ?? "").replace(/\s+/g, " ").trim();
    if (!clean) continue;
    if (TOOL_PREFIX_RE.test(clean) || PATH_RE.test(clean)) continue;
    return clean;
  }
  return input.starting ? "Starting up" : "Reading your message";
}

function isLegacyWorkerBriefMessage(msg: { mine: boolean; text: string }, brief?: string | null): boolean {
  if (msg.mine) return false;
  const text = (msg.text ?? "").trim();
  if (!text) return false;
  if (text.includes("Update this task's state and plan only through the MCP task/plan tools")) return true;
  if (!/^#\s*T-\d+\s*:/.test(text)) return false;
  if (text.includes("Do not post directly to chat rooms.")) return true;
  const flatBrief = (brief ?? "").replace(/\s+/g, " ").trim();
  if (flatBrief.length >= 24) {
    const sample = flatBrief.slice(0, Math.min(80, flatBrief.length));
    if (text.replace(/\s+/g, " ").includes(sample)) return true;
  }
  return false;
}

function formatOriginTime(at?: string | null): string | null {
  if (!at) return null;
  const ms = Date.parse(at);
  if (!Number.isFinite(ms)) return null;
  const d = new Date(ms);
  const now = new Date();
  const sameDay = d.getFullYear() === now.getFullYear() && d.getMonth() === now.getMonth() && d.getDate() === now.getDate();
  if (sameDay) return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const diffDays = Math.floor((now.getTime() - d.getTime()) / 86_400_000);
  if (diffDays >= 0 && diffDays < 7) {
    return `${d.toLocaleDateString([], { weekday: "short" })} ${d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`;
  }
  return d.toLocaleDateString([], { day: "numeric", month: "short" });
}

/** Your message in a thread: a warm bubble on the right. */
function UserBubble({
  message,
  text,
  files,
  queued,
  queuedWorking,
  queuedAgentName,
  onSendNow,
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
  files?: readonly ChatFile[];
  queued?: boolean;
  queuedWorking?: boolean;
  queuedAgentName?: string;
  onSendNow?: () => void;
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
  const client = store.getState().getClient();
  const shownFiles = files ?? message?.files ?? [];
  const { isIncident, receiptPill, moreMenu, wrap } = useThreadOpsChrome({
    message,
    canReport,
    localOpsReport,
    serverUnreachable,
    align: "end",
    onReport,
    onRetryOpsReport,
  });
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
        <div className="flex max-w-[420px] flex-col items-end gap-1.5">
          {shownFiles.length > 0 && (
            <div className="flex flex-wrap justify-end gap-1.5">
              {shownFiles.map((f, idx) => {
                const resolved = client ? client.resolveUrl(f.url) : f.url;
                return (
                  <button
                    key={`${f.url}-${idx}`}
                    type="button"
                    onClick={() => onOpenLink(resolved)}
                    className={
                      f.kind === "image"
                        ? `overflow-hidden rounded-[12px] border ${B_SUBTLE} ${BG_RAISED}`
                        : `inline-flex items-center gap-1.5 rounded-[10px] border ${B_SUBTLE} ${BG_RAISED} px-2.5 py-1.5 text-caption ${T_INK} hover:border-[var(--eh-border)]`
                    }
                  >
                    {f.kind === "image" ? (
                      <img src={resolved} alt={f.name || "Attachment"} className="max-h-[180px] max-w-[260px] object-cover" />
                    ) : (
                      <>
                        <Icon name="paperclip" className={FAINT_ICON_SM_CLS} />
                        <span className="max-w-[180px] truncate">{f.name}</span>
                      </>
                    )}
                  </button>
                );
              })}
            </div>
          )}
          {text.trim() !== "" && (
            <div className={`rounded-[18px] bg-[var(--eh-bubble-mine)] px-4 py-[11px] text-chat leading-[1.5] ${T_INK}`}>
              <Markdown source={text} onOpenLink={onOpenLink} />
            </div>
          )}
        </div>
      )}
      {queued && (
        <div data-testid="thread-queued-row" className={`flex items-center justify-end gap-2 px-1 text-caption ${T_FAINT}`}>
          <span>{queuedWorking ? `Waiting for ${queuedAgentName ?? "assistant"} to finish` : "Not read yet"}</span>
          {onSendNow && (
            <button
              type="button"
              data-testid="thread-queued-send-now"
              onClick={onSendNow}
              className={`font-semibold ${T_INK} hover:underline`}
            >
              Send now
            </button>
          )}
        </div>
      )}
      {receiptPill}
      {moreMenu}
    </div>
  );
  return wrap(bubbleBody);
}

/** A teammate's turn: its tile, its name with where and when, its words, then anything it carries (a plan, its steps). */
function ThreadTurn({
  message,
  teammate,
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
  const meta = [message.role, message.place, message.time].filter((part) => Boolean(part && part.trim())).join(" · ");
  const { receiptPill, moreMenu, wrap } = useThreadOpsChrome({
    message,
    canReport,
    localOpsReport,
    serverUnreachable,
    align: "start",
    onReport,
    onRetryOpsReport,
  });
  const turnBody = (
    <div className="group flex gap-[13px]" data-author-agent-id={message.authorAgentId ?? undefined}>
      <TurnAvatar name={teammate ?? message.authorAgentId ?? message.author} isLead={message.role === "Lead"} />
      <div className="min-w-0 flex-1">
        <div className={`flex min-w-0 items-baseline gap-2 text-row leading-[1.4] font-semibold tracking-[-0.01em] ${T_INK}`}>
          <span className="truncate">{message.author}</span>
          {meta && <span className={`truncate text-list font-normal tracking-normal ${T_FAINT}`}>{meta}</span>}
        </div>
        {message.text && (
          <div className={`mt-0.5 text-chat leading-[1.55] ${T_INK}`}>
            <Markdown source={message.text} onOpenLink={onOpenLink} />
          </div>
        )}
        {message.refs && message.refs.length > 0 && (
          <div className={`mt-2.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-list ${T_FAINT}`}>
            {message.refs.map((ref, idx) => (
              <span key={`${ref.label}-${idx}`} className="inline-flex items-center gap-1.5">
                {idx > 0 && <span aria-hidden="true">·</span>}
                {ref.url ? (
                  <button
                    type="button"
                    onClick={() => onOpenLink(ref.url!)}
                    className={`inline-flex items-center gap-1 ${TC} ${HOVER_INK}`}
                  >
                    {ref.kind === "pr" && <Icon name="git-branch" className="h-3 w-3" />}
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
        {receiptPill}
        {moreMenu}
        {children}
      </div>
    </div>
  );
  return wrap(turnBody);
}

function ThreadDetailsPanel({
  roomId,
  thread,
  fetchedTask,
  issue,
}: {
  roomId: number;
  thread: ChannelThreadItem;
  fetchedTask: TaskPage | null;
  issue: Issue | undefined;
}) {
  const state = useWorkspace((s) => s.state);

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

  return (
    <div data-testid="thread-details-panel" className={PANEL_CARD_CLS}>
      <dl className="flex flex-col gap-1.5 text-caption">
        {metaRows.map(
          ([label, value, mono]) =>
            value && (
              <div key={label} className="flex items-baseline gap-3">
                <dt className={`w-20 shrink-0 ${T_FAINT}`}>{label}</dt>
                <dd className={cn(`min-w-0 truncate ${T_INK}`, mono && "font-mono")}>{value}</dd>
              </div>
            ),
        )}
        <div className="flex items-baseline gap-3">
          <dt className={`w-20 shrink-0 ${T_FAINT}`}>Run</dt>
          <dd>
            <button
              type="button"
              className={`text-left font-medium ${T_INK} underline decoration-[var(--eh-border-heavy)] underline-offset-2 hover:opacity-80`}
              onClick={() =>
                tasksStateStore.getState().openTaskLauncher({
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
        <div className={`flex flex-col gap-1.5 border-t ${B_SUBTLE} pt-3`}>
          <div className={CAP_MUTED_CLS}>Sub-threads ({subtasks.length})</div>
          {subtasks.map((sub) => (
            <button
              key={sub.id}
              type="button"
              onClick={() => openRoomSidebarThread(roomId, `task:${sub.id}`)}
              className={`flex items-center gap-2 ${R_MD} px-2 py-1.5 text-left text-caption ${T_INK} ${TC} hover:bg-[var(--eh-hover)]`}
            >
              <Icon name="git-branch" className={FAINT_ICON_SM_CLS} />
              <span className="min-w-0 flex-1 truncate">{sub.title}</span>
              {sub.plan && (
                <span className={`shrink-0 tabular-nums ${T_FAINT}`}>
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
  const [infoOpen, setInfoOpen] = useState(false);
  const [infoSubPage, setInfoSubPage] = useState<null | "files" | "instructions" | "settings">(null);
  const [editingBrief, setEditingBrief] = useState(false);
  const [briefDraft, setBriefDraft] = useState("");
  const [savingBrief, setSavingBrief] = useState(false);
  const [liveSession, setLiveSession] = useState<LiveSessionState>(() => createInitialSessionState(null, []));
  const [roomLiveDoing, setRoomLiveDoing] = useState<string | null>(null);
  const [roomLiveActive, setRoomLiveActive] = useState(false);
  const [roomQueued, setRoomQueued] = useState<QueuedMessage[]>([]);
  const [roomStopped, setRoomStopped] = useState(false);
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
  const infoPopoverRef = useRef<HTMLDivElement | null>(null);
  const closeInfo = () => {
    setInfoOpen(false);
    setInfoSubPage(null);
    setEditingBrief(false);
  };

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
    setInfoOpen(false);
    setInfoSubPage(null);
    setEditingBrief(false);
    setLiveSession(createInitialSessionState(null, []));
    setRoomLiveDoing(null);
    setRoomLiveActive(false);
    setRoomQueued([]);
    setRoomStopped(false);
    setLiveScreenOpen(false);
  }, [thread.id]);

  useEffect(() => {
    if (!infoOpen) return undefined;
    const onPointer = (e: MouseEvent) => {
      if (infoPopoverRef.current && !infoPopoverRef.current.contains(e.target as Node)) closeInfo();
    };
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") closeInfo();
    };
    document.addEventListener("mousedown", onPointer);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onPointer);
      document.removeEventListener("keydown", onKey);
    };
  }, [infoOpen]);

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
          onEvent: (evt) => {
            setLiveSession((prev) => reduceSessionStream(prev, evt));
          },
        }).catch(() => undefined);
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [accessToken, activeSessionId, activeUrl, connectionMode, store]);

  // Subscribe to thread room SSE for calm live line, incoming messages, queued state, and turn endings.
  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview" || threadRoomId == null || typeof client.followRoomLive !== "function") {
      return undefined;
    }
    const ctrl = new AbortController();
    client
      .followRoomLive({
        room: threadRoomId,
        signal: ctrl.signal,
        onLegacyLive: (live) => {
          if (ctrl.signal.aborted) return;
          setRoomLiveActive(Boolean(live));
          setRoomLiveDoing(live?.doing ?? null);
          if (live) setRoomStopped(false);
        },
        onStreamEvent: (evt) => {
          if (ctrl.signal.aborted) return;
          if (evt.kind === "snapshot") {
            setRoomLiveActive(Boolean(evt.payload.live));
            setRoomLiveDoing(evt.payload.live?.doing ?? null);
            if (evt.payload.live) setRoomStopped(false);
          } else if (evt.kind === "chat_message") {
            const incoming = evt.payload.message;
            setFetchedMsgs((prev) => {
              const list = prev ?? [];
              const idx = list.findIndex((m) => m.id === incoming.id);
              if (idx >= 0) {
                const next = [...list];
                next[idx] = incoming;
                return next;
              }
              return [...list, incoming];
            });
            if (!incoming.mine && !incoming.event) setRoomStopped(false);
          } else if (evt.kind === "queue") {
            setRoomQueued(evt.payload.queued);
          } else if (evt.kind === "turn_end") {
            setRoomLiveActive(false);
            setRoomLiveDoing(null);
            const rawReason = (evt.payload as { reason?: unknown }).reason;
            const reason = typeof rawReason === "string" ? rawReason : "";
            if (reason === "stopped") setRoomStopped(true);
            else if (reason === "replied" || reason === "idle") setRoomStopped(false);
          }
        },
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [connectionMode, store, threadRoomId]);

  const effectivePlanSteps = useMemo<ThreadPlanStepView[]>(() => {
    if (thread.kind === "discussion") return [];
    if (fetchedTask?.fullPlan?.steps?.length) return planStepsToViews(fetchedTask.fullPlan.steps);
    return thread.planSteps ?? [];
  }, [fetchedTask, thread.kind, thread.planSteps]);

  const outputs = useMemo(() => collectThreadOutputs(fetchedTask, thread), [fetchedTask, thread]);
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const cloudVmEnabled = useMemo(() => {
    void kernelVersion;
    return getDesktopKernel() === null || isCloudVmPluginEnabled();
  }, [kernelVersion]);
  const liveScreenTarget = useMemo(() => {
    void kernelVersion;
    return resolveDesktopLiveScreen(state, {
      browserEnabled: isBrowserPluginEnabled(),
      cloudVmEnabled,
    });
  }, [cloudVmEnabled, kernelVersion, state]);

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
  const effectiveTitle = fetchedTask?.title || threadIssue?.title || thread.title;
  const effectiveGroup = thread.group;
  const isWorking = effectiveGroup === "working" || Boolean(liveSession.head?.running) || roomLiveActive;
  const isWaiting = effectiveGroup === "waiting" || Boolean(pendingSessionQuestion);
  const rawBrief = fetchedTask?.body ?? threadIssue?.body ?? fetchedDetail?.work?.brief ?? null;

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
              queued: Boolean(m.queued),
              files: m.files ?? undefined,
            };
          })
        : (thread.messages ?? []);
    return raw.filter((m) => !isLegacyRecheckMessage(m) && !isLegacyWorkerBriefMessage(m, rawBrief));
  }, [fetchedMsgs, rawBrief, state?.agents, thread.messages, thread.workerName]);
  const hasInlineDecision = useMemo(
    () => hasOpenInlineDecision(messages, thread.taskId ?? fetchedTask?.id ?? threadIssue?.id),
    [fetchedTask?.id, messages, thread.taskId, threadIssue?.id],
  );

  const effectiveAssigneeKind = fetchedDetail?.assigneeKind ?? thread.assigneeKind ?? (thread.assigneeAgentId ? "agent" : "human");
  const effectiveAssigneeAgentId = fetchedDetail?.assigneeAgentId ?? thread.assigneeAgentId ?? null;
  const effectiveAssigneeAgent = effectiveAssigneeAgentId ? state?.agents?.find((a) => a.id === effectiveAssigneeAgentId) : undefined;
  const assigneeLabel =
    effectiveAssigneeKind === "agent" && effectiveAssigneeAgentId ? (effectiveAssigneeAgent?.name ?? effectiveAssigneeAgentId) : "You";
  const threadAgentId = fetchedDetail?.assigneeAgentId ?? fetchedDetail?.agentId ?? threadIssue?.agent ?? thread.teammate ?? null;
  const threadAgent = threadAgentId ? state?.agents?.find((a) => a.id === threadAgentId) : undefined;
  const threadAgentName =
    threadAgent?.name ?? (thread.workerName?.trim() || (effectiveAssigneeKind === "agent" ? assigneeLabel : "OpenSecond"));
  const threadAgentRole = roleForWho(threadAgent?.name ?? threadAgent?.id ?? threadAgentName);
  const queuedIdsInMessages = useMemo(() => {
    const ids = new Set<number>();
    for (const m of messages) {
      if (m.mine && m.queued && m.messageId != null) ids.add(m.messageId);
    }
    return ids;
  }, [messages]);
  const extraQueuedItems = useMemo(() => roomQueued.filter((q) => !queuedIdsInMessages.has(q.id)), [roomQueued, queuedIdsInMessages]);
  const hasAnyQueued = queuedIdsInMessages.size > 0 || extraQueuedItems.length > 0;
  const currentPlanStep = effectivePlanSteps.find((s) => s.state === "doing")?.title ?? null;
  const calmLiveLine = resolveThreadLiveLine({
    doing: roomLiveDoing ?? thread.activeHeadline ?? null,
    planStep: currentPlanStep,
    starting: isWorking && !roomLiveDoing && !thread.activeHeadline,
  });
  const isDone = effectiveGroup === "resolved" || fetchedDetail?.status === "done";
  const isStuck = fetchedDetail?.activity === "error";
  const statusKind: "running" | "waiting" | "done" | "failed" | "stopped" | "ready" = isWorking
    ? "running"
    : isWaiting
      ? "waiting"
      : isDone
        ? "done"
        : isStuck
          ? "failed"
          : roomStopped && !hasAnyQueued
            ? "stopped"
            : "ready";
  const anchorMsg = fetchedDetail?.anchorMessage ?? null;
  const anchorAlreadyShown = useMemo(() => {
    const first = messages[0];
    if (!anchorMsg || !first) return false;
    if (first.messageId === anchorMsg.id) return true;
    const anchorText = anchorMsg.text.trim();
    return Boolean(first.mine && anchorText !== "" && first.text.trim() === anchorText);
  }, [anchorMsg, messages]);
  const effectiveBudgetCap =
    fetchedDetail?.budgetAllocatedCents ?? fetchedDetail?.work?.budgetAllocatedCents ?? thread.budgetAllocatedCents ?? null;
  const effectiveBudgetSpent = fetchedDetail?.budgetSpentCents ?? fetchedDetail?.work?.budgetSpentCents ?? thread.budgetSpentCents ?? 0;
  const showBudgetPill = effectiveBudgetCap != null && effectiveBudgetCap > 0;
  const threadRef = canonicalThreadRef({ threadRoomId, taskId: thread.taskId, sessionId: activeSessionId });
  const threadAssignRef = threadRef ?? thread.id;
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
  const applyDetail = (detail: ThreadDetail) => {
    setFetchedDetail(detail);
    const page = threadDetailToTaskPage(detail);
    if (page) setFetchedTask(page);
    if (Array.isArray(detail.messages)) setFetchedMsgs(detail.messages);
  };
  const refreshThreadDetail = async () => {
    setTaskReloadTick((t) => t + 1);
    onRefreshThreads?.();
    const client = liveClient();
    if (client && threadRef && typeof client.getThread === "function") {
      applyDetail(await client.getThread(threadRef));
    }
  };
  const refreshQuiet = () => run(refreshThreadDetail());

  const resolutionDismissed = edits.dismissedResolutionIds.includes(thread.id) || edits.postedResolutionIds.includes(thread.id);
  const showResolutionBar =
    thread.kind === "discussion" &&
    effectivePlanSteps.length === 0 &&
    !resolutionDismissed &&
    Boolean(thread.consensusSummary || messages.length >= 2);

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
      navigateToBrowserRoute(store.getState().navigate, BROWSER_PAGE_ROUTE_ID);
      return;
    }
    if (!cloudVmEnabled) return;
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
        await tryThreadRoute(threadRef, client.updateThread && ((r) => client.updateThread(r, { stop: true })), async () => {
          if (thread.taskId != null) await client.applySettings({ taskStop: thread.taskId });
          else if (activeSessionId) await client.stopSession(activeSessionId);
        });
        setRoomLiveActive(false);
        setRoomLiveDoing(null);
        if (!hasAnyQueued) setRoomStopped(true);
        refreshQuiet();
      }
      pushToast({ title: "Stopped worker", description: effectiveTitle, tone: "info" });
    } catch (err) {
      toastErr("Could not stop", err);
    } finally {
      setStopping(false);
    }
  };

  const handleSendNow = async (messageId?: number) => {
    try {
      const client = liveClient();
      if (!client) return;
      let usedCanonical = false;
      if (threadRef && typeof client.sendNowThread === "function") {
        try {
          await client.sendNowThread(threadRef, messageId != null ? { messageId } : {});
          usedCanonical = true;
        } catch (err) {
          if (!isUnsupportedThreadRoute(err)) throw err;
        }
      }
      if (!usedCanonical && messageId != null) {
        await client.applySettings({ queueRunNow: { room: threadRoomId ?? roomId, message: messageId } });
        setRoomQueued((prev) => prev.filter((q) => q.id !== messageId));
      }
      setRoomStopped(false);
      refreshQuiet();
    } catch (err) {
      toastErr("Could not send now", err);
    }
  };

  const handleSaveBrief = async () => {
    const taskId = thread.taskId ?? fetchedTask?.id ?? threadIssue?.id ?? null;
    if (taskId == null || savingBrief) return;
    setSavingBrief(true);
    try {
      const client = liveClient();
      if (client) {
        const ref = taskId === thread.taskId ? threadRef : canonicalThreadRef({ threadRoomId, taskId, sessionId: activeSessionId });
        const body = briefDraft.trim();
        await tryThreadRoute(ref, client.updateThreadWork && ((r) => client.updateThreadWork(r, { brief: body })), () =>
          client.applySettings({ taskSet: { id: taskId, body } }),
        );
      }
      setEditingBrief(false);
      refreshQuiet();
      pushToast({ title: "Instructions saved", tone: "success" });
    } catch (err) {
      toastErr("Could not save instructions", err);
    } finally {
      setSavingBrief(false);
    }
  };

  const handleStartNow = async () => {
    if (thread.taskId == null) return;
    try {
      const client = liveClient();
      if (client) {
        await tryThreadRoute(threadRef, client.updateThread && ((r) => client.updateThread(r, { start: true })), () =>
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
        await tryThreadRoute(threadRef, client.updateThreadWork && ((r) => client.updateThreadWork(r, { decideChoice: choice })), () =>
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
      const result = await sendToThread(
        client,
        { threadRoomId, parentRoomId: roomId, taskId: thread.taskId, sessionId: activeSessionId, isWorking },
        { text, files: filesToSend },
      );
      setRoomStopped(false);
      if (result.messageId != null || result.queued) {
        const optimisticId = result.messageId ?? -Date.now();
        const optimistic: ChatMsg = {
          id: optimisticId,
          mine: true,
          text,
          time: "just now",
          at: new Date().toISOString(),
          ...(filesToSend.length > 0 ? { files: filesToSend } : {}),
          ...(result.queued ? { queued: true } : {}),
        };
        setFetchedMsgs((prev) => {
          const list = prev ?? [];
          if (result.messageId != null && list.some((m) => m.id === result.messageId)) {
            return list.map((m) => (m.id === result.messageId ? { ...m, queued: Boolean(result.queued) } : m));
          }
          return [...list, optimistic];
        });
      }
      refreshQuiet();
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
      run(handleSend());
    }
  };

  const placeholder = isWaiting || hasInlineDecision ? `Or answer ${threadAgentName} here` : `Message ${threadAgentName}`;
  const originTimeLabel = formatOriginTime(anchorMsg?.at ?? fetchedDetail?.createdAt ?? null);
  const originRoomName = anchorMsg?.roomName || parentRoomName;
  const originLabel = originTimeLabel ? `${originTimeLabel} · ${originRoomName}` : originRoomName;
  const filesCount = outputs.totalCount;
  const hasComposerContent = Boolean(draft.trim() || pendingFiles.length > 0);

  const handleOpenOrigin = () => {
    const targetRoom = anchorMsg?.room ?? roomId;
    const targetMsgId = anchorMsg?.id;
    if (expanded) onToggleExpand();
    if (targetMsgId != null && targetMsgId > 0) {
      store
        .getState()
        .jumpToMessage(targetRoom, targetMsgId)
        .catch(() => undefined);
    } else if (targetRoom !== roomId) {
      store.getState().navigate({ kind: "room", roomId: targetRoom });
    }
  };

  return (
    <div
      data-testid="thread-detail-view"
      data-thread-pane="true"
      className={`relative flex min-h-0 flex-1 flex-col overflow-hidden ${BG_MAIN}`}
    >
      {/* Calm 60px header: agent face + name + topic (one tap opens info popover), expand wide, close */}
      <header
        className={cn(
          `relative z-20 flex h-[60px] shrink-0 items-center gap-2.5 border-b ${B_SUBTLE}`,
          w1 ? "pr-[18px] pl-5" : "pr-3 pl-4",
        )}
      >
        <div ref={infoPopoverRef} className="relative min-w-0 flex-1">
          <button
            type="button"
            data-testid="thread-info-trigger"
            aria-expanded={infoOpen}
            onClick={() => (infoOpen ? closeInfo() : setInfoOpen(true))}
            className={`flex max-w-full min-w-0 items-center gap-2.5 rounded-[12px] px-2 py-1 text-left ${TC} hover:bg-[var(--eh-hover)]`}
          >
            <CastTile role={threadAgentRole} size={32} radius={9} />
            <div className="flex min-w-0 flex-1 flex-col leading-tight">
              <span className={`truncate text-body font-semibold tracking-[-0.015em] ${T_INK}`}>{threadAgentName}</span>
              <span data-testid={titleTestId} className={`truncate text-caption ${T_MUTED}`}>
                {effectiveTitle}
              </span>
            </div>
            <Icon name="chevron-down" className={FAINT_ICON_SM_CLS} />
          </button>

          {infoOpen && (
            <div
              data-testid="thread-info-popover"
              className={`absolute top-[calc(100%+8px)] left-0 z-40 flex max-h-[min(78vh,640px)] w-[392px] max-w-[calc(100vw-32px)] flex-col overflow-hidden rounded-[18px] border ${B_DEF} bg-[var(--eh-surface-popover)] shadow-xl`}
            >
              <div className={`flex items-center justify-between gap-2 border-b ${B_SUBTLE} px-4 py-3`}>
                {infoSubPage !== null ? (
                  <button
                    type="button"
                    data-testid="thread-info-back"
                    onClick={() => {
                      setEditingBrief(false);
                      setInfoSubPage(null);
                    }}
                    className={`inline-flex items-center gap-1 text-list font-medium ${T_MUTED} ${HOVER_INK}`}
                  >
                    <Icon name="chevron-left" className="h-4 w-4" />
                    <span>Back</span>
                  </button>
                ) : (
                  <span className={`truncate text-body font-semibold ${T_INK}`}>{effectiveTitle}</span>
                )}
                <IconButton
                  size="sm"
                  variant="ghost"
                  aria-label="Close thread info"
                  icon={<Icon name="x" className="h-4 w-4" />}
                  onClick={closeInfo}
                />
              </div>

              <div className="min-h-0 flex-1 overflow-y-auto p-4">
                {infoSubPage === null && (
                  <div className="flex flex-col gap-4">
                    <div className={`flex items-center gap-2 text-caption ${T_MUTED}`}>
                      <CastTile role={threadAgentRole} size={20} radius={6} />
                      <span>{`${threadAgentName} ${STATUS_TEXT[statusKind]}`}</span>
                    </div>

                    {effectivePlanSteps.length > 0 && (
                      <InlinePlanBlock key={thread.id} steps={effectivePlanSteps} onOpenExternal={onOpenExternal} />
                    )}

                    <div className={`flex flex-col border-t ${B_SUBTLE} pt-1`}>
                      <div className="relative">
                        <InfoNavRow
                          testId="thread-info-row-agent"
                          label="Agent"
                          value={assigneeLabel}
                          onClick={() => setAssignOpen((open) => !open)}
                        />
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
                      <InfoNavRow
                        testId="thread-info-row-files"
                        label="Files"
                        value={filesCount > 0 ? filesCount : "None"}
                        onClick={() => setInfoSubPage("files")}
                      />
                      <InfoNavRow
                        testId="thread-info-row-instructions"
                        label="Full instructions"
                        onClick={() => setInfoSubPage("instructions")}
                      />
                      <InfoNavRow
                        testId="thread-info-row-settings"
                        label="Model, computer, alerts"
                        border={false}
                        onClick={() => setInfoSubPage("settings")}
                      />
                    </div>
                  </div>
                )}

                {infoSubPage === "files" && (
                  <Suspense fallback={<div className={`text-caption ${T_FAINT}`}>Loading files…</div>}>
                    <LazyThreadOutputsPanel outputs={outputs} onOpenExternal={onOpenExternal} />
                  </Suspense>
                )}

                {infoSubPage === "instructions" && (
                  <div className="flex flex-col gap-3">
                    {editingBrief ? (
                      <>
                        <Textarea
                          value={briefDraft}
                          onChange={(e) => setBriefDraft(e.target.value)}
                          rows={6}
                          aria-label="Full instructions"
                          placeholder="What done looks like…"
                        />
                        <div className="flex justify-end gap-1.5">
                          <Button size="sm" variant="ghost" onClick={() => setEditingBrief(false)}>
                            Cancel
                          </Button>
                          <Button size="sm" loading={savingBrief} onClick={() => run(handleSaveBrief())}>
                            Save
                          </Button>
                        </div>
                      </>
                    ) : (
                      <>
                        <p className={`whitespace-pre-wrap text-caption leading-relaxed ${T_INK}`}>
                          {rawBrief?.trim() || "No instructions yet."}
                        </p>
                        {(thread.taskId ?? fetchedTask?.id ?? threadIssue?.id) != null && (
                          <div className="flex justify-end">
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => {
                                setBriefDraft(rawBrief ?? "");
                                setEditingBrief(true);
                              }}
                            >
                              Edit instructions
                            </Button>
                          </div>
                        )}
                      </>
                    )}
                  </div>
                )}

                {infoSubPage === "settings" && (
                  <div className="flex flex-col gap-3">
                    <ThreadDetailsPanel roomId={roomId} thread={thread} fetchedTask={fetchedTask} issue={threadIssue} />
                    {showBudgetPill && (
                      <div className={`flex items-center justify-between ${R_MD} border ${B_SUBTLE} px-3 py-2 text-caption`}>
                        <span className={T_MUTED}>Budget</span>
                        <span className={`tabular-nums ${T_INK}`}>
                          ${(effectiveBudgetSpent / 100).toFixed(2)} / ${(effectiveBudgetCap / 100).toFixed(2)}
                        </span>
                      </div>
                    )}
                    {liveScreenTarget && (
                      <Button
                        size="sm"
                        variant="secondary"
                        iconLeft={<Icon name="monitor" className="h-3.5 w-3.5" />}
                        onClick={() => run(handleOpenLiveScreen())}
                      >
                        {liveScreenTarget.label}
                      </Button>
                    )}
                    <div className={`flex flex-wrap gap-2 border-t ${B_SUBTLE} pt-3`}>
                      {isWorking ? (
                        <Button
                          size="sm"
                          variant="secondary"
                          disabled={stopping}
                          onClick={() => {
                            setInfoOpen(false);
                            run(handleStop());
                          }}
                        >
                          Stop
                        </Button>
                      ) : thread.taskId != null && !isDone ? (
                        <Button
                          size="sm"
                          variant="secondary"
                          onClick={() => {
                            setInfoOpen(false);
                            run(handleStartNow());
                          }}
                        >
                          Start now
                        </Button>
                      ) : null}
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => {
                          const resolved = isDone;
                          patchRoomPreviewEdits(roomId, (prev) => ({
                            ...prev,
                            resolvedThreadIds: resolved
                              ? prev.resolvedThreadIds.filter((id) => id !== thread.id)
                              : [...prev.resolvedThreadIds, thread.id],
                            reopenedThreadIds: resolved
                              ? [...prev.reopenedThreadIds, thread.id]
                              : prev.reopenedThreadIds.filter((id) => id !== thread.id),
                          }));
                          setInfoOpen(false);
                          pushToast({ title: resolved ? "Thread reopened" : "Thread resolved", tone: "info" });
                        }}
                      >
                        {isDone ? "Reopen thread" : "Mark resolved"}
                      </Button>
                    </div>
                  </div>
                )}
              </div>
            </div>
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
          <IconButton
            size="sm"
            variant="ghost"
            data-testid={closeTestId}
            aria-label={w1 ? "Close thread" : "Back to threads"}
            icon={<Icon name="x" className="h-4 w-4" />}
            onClick={onBack}
          />
          {w1 && <SunMoonToggle />}
          {linuxControls}
        </div>
      </header>

      {/* Scrollable chronological thread conversation stream */}
      <div className="min-h-0 flex-1 overflow-y-auto px-6 pt-5 pb-4">
        <div className={cn("flex flex-col gap-[22px]", expanded && "mx-auto w-full max-w-[720px]")}>
          <div className="flex flex-col gap-3">
            <button
              type="button"
              data-testid="thread-origin-link"
              onClick={handleOpenOrigin}
              className={`inline-flex w-fit items-center gap-1 text-caption ${T_FAINT} ${TC} ${HOVER_INK}`}
            >
              <span>{originLabel}</span>
              <Icon name="chevron-right" className="h-3.5 w-3.5" />
            </button>
            {!anchorAlreadyShown && anchorMsg && (anchorMsg.text.trim() !== "" || (anchorMsg.files?.length ?? 0) > 0) && (
              <div data-testid="thread-origin-message">
                <UserBubble text={anchorMsg.text} files={anchorMsg.files} onOpenLink={onOpenExternal} />
              </div>
            )}
          </div>

          {messages.map((msg) => {
            const opsProps = {
              message: msg,
              roomId: threadRoomId ?? roomId,
              canReport: canReportInThread,
              localOpsReport: msg.messageId ? (opsOutboxByMessage[msg.messageId] ?? null) : null,
              serverUnreachable,
              onReport: openReportForThreadMessage,
              onRetryOpsReport: retryThreadOpsReport,
              onReportAgainFromCard: handleReportAgainFromCard,
              onNavigate: navigateRoute,
              onOpenLink: onOpenExternal,
            };
            return msg.mine ? (
              <UserBubble
                key={msg.id}
                {...opsProps}
                text={msg.text}
                files={msg.files}
                queued={msg.queued}
                queuedWorking={isWorking}
                queuedAgentName={threadAgentName}
                onSendNow={msg.messageId != null ? () => run(handleSendNow(msg.messageId)) : undefined}
              />
            ) : (
              <ThreadTurn
                key={msg.id}
                {...opsProps}
                teammate={msg.authorAgentId ?? thread.teammate ?? msg.author}
                onDecisionAnswered={refreshQuiet}
              />
            );
          })}

          {extraQueuedItems.map((q) => (
            <UserBubble
              key={`queued-${q.id}`}
              text={q.fullText ?? q.text}
              queued
              queuedWorking={isWorking}
              queuedAgentName={threadAgentName}
              onSendNow={() => run(handleSendNow(q.id))}
              onOpenLink={onOpenExternal}
            />
          ))}

          {liveDelegationBlocks.length > 0 && (
            <Suspense fallback={null}>
              <LazyMessageBlocks
                blocks={liveDelegationBlocks.map((block) => ({ kind: "delegation_group", payload: block }))}
                roomId={roomId}
                onDecisionAnswered={() => {
                  setTaskReloadTick((t) => t + 1);
                  onRefreshThreads?.();
                }}
                onNavigate={(next) => store.getState().navigate(next)}
                onOpenExternal={onOpenExternal}
              />
            </Suspense>
          )}

          {isWaiting && decision && (!hasInlineDecision || Boolean(matchingApproval)) && (
            <div
              data-testid="thread-waiting-callout"
              className={`flex flex-col gap-3 ${R_CARD} border ${B_DEF} bg-[var(--eh-surface-raised)]/55 p-4`}
            >
              <div className="flex items-center justify-between gap-2 text-caption">
                <span className="inline-flex items-center gap-1.5 font-medium text-[var(--eh-warn-text)]">
                  <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-warn)]" />
                  <span>Waiting on you</span>
                </span>
                {decision.refLabel && <span className={`tabular-nums ${T_FAINT}`}>{decision.refLabel}</span>}
              </div>
              <div className="flex flex-col gap-1">
                <div className={`text-body font-semibold ${T_INK}`}>{decision.question}</div>
                {decision.context && <p className={`text-caption leading-relaxed ${T_MUTED}`}>{decision.context}</p>}
              </div>
              {decisionDraft && (
                <div className={`flex flex-col gap-1.5 ${R_MD} border ${B_SUBTLE} ${BG_MAIN} px-3 py-2`}>
                  <div className={`flex items-center justify-between text-micro ${T_FAINT}`}>
                    <span>Draft message</span>
                    <button
                      type="button"
                      onClick={() =>
                        run(copyToClipboard(decisionDraft).then((ok) => ok && pushToast({ title: "Copied draft", tone: "info" })))
                      }
                      className={`font-medium ${T_MUTED} ${HOVER_INK}`}
                    >
                      Copy
                    </button>
                  </div>
                  <p className={`whitespace-pre-wrap text-caption ${T_INK}`}>{decisionDraft}</p>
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
                    onClick={() => run(handleDecision(opt, idx))}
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

          {isWorking && (
            <button
              type="button"
              data-testid="thread-live-line"
              onClick={() => setInfoOpen(true)}
              className={`flex w-fit max-w-full items-center gap-2.5 rounded-full py-1 pr-3 pl-0.5 text-left text-caption ${T_MUTED} ${TC} ${HOVER_INK}`}
            >
              <CastTile role={threadAgentRole} size={24} radius={7} />
              <span className="truncate">{calmLiveLine}</span>
              <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 animate-pulse rounded-full bg-[var(--eh-text-faint)]" />
            </button>
          )}

          {!isWorking && !hasAnyQueued && isDone && (
            <div data-testid="thread-status-done" className={`inline-flex items-center gap-1.5 text-caption ${T_FAINT}`}>
              <Icon name="check-circle" className="h-4 w-4 text-[var(--eh-success)]" />
              <span>Finished</span>
            </div>
          )}

          {!isWorking && !hasAnyQueued && !isDone && isStuck && (
            <div data-testid="thread-status-stuck" className="inline-flex items-center gap-2 text-caption text-[var(--eh-danger)]">
              <Icon name="alert-circle" className="h-4 w-4" />
              <span>{`${threadAgentName} is stuck`}</span>
              <button
                type="button"
                data-testid="thread-status-retry"
                onClick={() => run(handleStartNow())}
                className={`font-semibold ${T_INK} hover:underline`}
              >
                Try again
              </button>
            </div>
          )}

          {!isWorking && !hasAnyQueued && !isDone && !isStuck && roomStopped && (
            <div data-testid="thread-status-stopped" className={`text-caption ${T_FAINT}`}>
              {`You stopped ${threadAgentName}. Write to carry on.`}
            </div>
          )}
        </div>
      </div>

      {showResolutionBar && (
        <div
          data-testid="thread-resolution-bar"
          className={cn(
            `mx-3 mb-2 flex shrink-0 items-center justify-between gap-3 ${R_CARD} border ${B_SUBTLE} bg-[var(--eh-surface-raised)]/65 px-3.5 py-2.5`,
            expanded && "mx-auto w-full max-w-[720px]",
          )}
        >
          <div className="min-w-0 flex-1">
            <div className={`truncate text-list font-semibold ${T_INK}`}>{thread.consensusSummary ?? "Ready to wrap up?"}</div>
            <div className={`truncate text-caption ${T_MUTED}`}>Post to channel &amp; save to memory?</div>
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
              onClick={() => run(handlePostResolution())}
            >
              Post to channel
            </Button>
          </div>
        </div>
      )}

      {/* Single unified composer dispatching via sendToThread(); Stop stays visible while busy and Send joins once there is text */}
      <div className="shrink-0 px-6 pb-[18px]">
        <div
          className={cn(
            `flex flex-col rounded-[20px] border ${B_DEF} bg-[var(--eh-card-bg)] pt-3.5 pr-3 pb-2.5 pl-[18px] eh-w1-lift ${TC} focus-within:border-[var(--eh-border-heavy)] hover:border-[var(--eh-border-heavy)]`,
            expanded && "mx-auto w-full max-w-[720px]",
          )}
        >
          {pendingFiles.length > 0 && (
            <div className="mb-2 flex flex-wrap gap-1.5">
              {pendingFiles.map((f, idx) => (
                <span
                  key={`${f.name}-${idx}`}
                  className={`inline-flex items-center gap-1 rounded-[var(--eh-radius-sm)] ${BG_RAISED} px-2 py-0.5 text-micro ${T_MUTED}`}
                >
                  <Icon name="paperclip" className="h-3 w-3" />
                  <span className="max-w-[140px] truncate">{f.name}</span>
                  <button
                    type="button"
                    aria-label={`Remove ${f.name}`}
                    onClick={() => setPendingFiles((prev) => prev.filter((_, i) => i !== idx))}
                    className={`${T_FAINT} ${HOVER_INK}`}
                  >
                    <Icon name="x" className="h-2.5 w-2.5" />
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
            className={`w-full resize-none bg-transparent text-chat leading-[1.5] ${T_INK} placeholder:text-[var(--eh-text-faint)] focus:outline-none`}
          />

          <div className="mt-2.5 -ml-2 flex items-center gap-1">
            <input
              ref={fileInputRef}
              type="file"
              multiple
              className="hidden"
              onChange={(e) => {
                run(handleAttachFiles(e.target.files));
                e.target.value = "";
              }}
            />
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Attach file"
              icon={<Icon name="plus" className="h-4 w-4" />}
              onClick={() => fileInputRef.current?.click()}
            />
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Apps"
              icon={<Icon name="layout-grid" className="h-4 w-4" />}
              onClick={() => navigateRoute({ kind: "connections" })}
            />
            <span className="flex-1" />
            {isWorking && (
              <Button
                size="sm"
                variant="secondary"
                data-testid="thread-stop-btn"
                disabled={stopping}
                className="h-[34px] rounded-full px-3 text-list"
                iconLeft={<Icon name="square" weight="fill" className="h-3 w-3" />}
                onClick={() => run(handleStop())}
              >
                Stop
              </Button>
            )}
            {(!isWorking || hasComposerContent) && (
              <button
                type="button"
                data-testid="thread-composer-send"
                aria-label="Send thread message"
                disabled={sending || !hasComposerContent}
                onClick={() => run(handleSend())}
                className={cn(
                  `ml-1 inline-flex h-[34px] w-[34px] items-center justify-center rounded-full ${TC}`,
                  hasComposerContent
                    ? "bg-[var(--eh-cta)] text-[var(--eh-cta-fg)] hover:bg-[var(--eh-cta-hover)]"
                    : `bg-[var(--eh-pressed)] ${T_MUTED}`,
                )}
              >
                <Icon name="arrow-up" className="h-4 w-4" />
              </button>
            )}
          </div>
        </div>
      </div>

      {cloudVmEnabled && liveScreenOpen && liveScreenVm && (
        <Suspense fallback={null}>
          {(() => {
            const client = store.getState().getClient();
            return (
              <LazyLiveScreenModal
                open={liveScreenOpen}
                vm={liveScreenVm}
                createScreenSession={client ? (req) => client.createScreenSession(req) : undefined}
                sendScreenSignal={client ? (id, req) => client.sendScreenSignal(id, req) : undefined}
                takeoverScreenSession={client ? (id, req) => client.takeoverScreenSession(id, req) : undefined}
                handbackScreenSession={client ? (id, req) => client.handbackScreenSession(id, req) : undefined}
                closeScreenSession={client ? (id) => client.closeScreenSession(id) : undefined}
                onOpenChange={(open) => {
                  setLiveScreenOpen(open);
                  if (!open) setLiveScreenVm(null);
                }}
              />
            );
          })()}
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
