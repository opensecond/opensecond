import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { ChatFile, ChatMsg, SessionStep, TaskPage } from "@/api/types.ts";
import { Button, CastTile, Checkbox, DropdownMenu, Icon, IconButton, Markdown, cn, useToast } from "@/design-system/index.ts";
import { SunMoonToggle } from "@/features/shell/SunMoonToggle.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { roleForWho } from "./castWho.ts";
import "./sidebarW1.css";
import { patchRoomPreviewEdits, useRoomPreviewEdits } from "./roomSidebarStore.ts";
import {
  planStepsToViews,
  type ChannelThreadItem,
  type ThreadDecisionView,
  type ThreadMessageView,
  type ThreadMilestoneView,
  type ThreadPlanStepView,
  type ThreadToolStepView,
} from "./threadModel.ts";

export interface ThreadDetailViewProps {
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

function InlinePlanBlock({
  steps,
  isWorking,
  threadKey,
  summaryNote,
  durationLabel,
  onOpenExternal,
}: {
  steps: readonly ThreadPlanStepView[];
  isWorking: boolean;
  threadKey: string;
  summaryNote?: string | null;
  durationLabel?: string | null;
  onOpenExternal: (url: string) => void;
}) {
  const [planOpen, setPlanOpen] = useState(isWorking);
  const [showEarlierDone, setShowEarlierDone] = useState(false);
  const [showUpcoming, setShowUpcoming] = useState(false);

  useEffect(() => {
    setPlanOpen(isWorking);
    setShowEarlierDone(false);
    setShowUpcoming(false);
  }, [threadKey, isWorking]);

  if (steps.length === 0) return null;

  const doneSteps = steps.filter((s) => s.state === "done" || s.state === "skipped");
  const activeStep = steps.find((s) => s.state === "doing") ?? null;
  const upcomingSteps = steps.filter((s) => s.state === "todo" || s.state === "blocked");
  const doneCount = doneSteps.length;
  // "4 of 5 steps": what is done; the step at work shows itself below with its spinner.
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
          <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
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

  // Short plans show every step; a long one folds what is long done and what is still ahead.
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
        <Icon name="chevron-down" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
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
            className="flex h-[31px] items-center gap-2.5 text-left text-body text-[var(--eh-text-faint)] transition-colors hover:text-[var(--eh-text-muted)]"
          >
            <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>
              {hiddenDoneCount} earlier {hiddenDoneCount === 1 ? "step" : "steps"} done
            </span>
          </button>
        )}

        {visibleDoneSteps.map((step) => (
          <div key={step.id} className="flex h-[31px] items-center gap-2.5 text-body text-[var(--eh-text-muted)]">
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
          <div className="flex h-[31px] items-center gap-2.5 text-body font-medium text-[var(--eh-text)]">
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
            className="flex h-[31px] items-center gap-2.5 text-left text-body text-[var(--eh-text-faint)] transition-colors hover:text-[var(--eh-text-muted)]"
          >
            <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>
              {upcomingSteps.length} upcoming {upcomingSteps.length === 1 ? "step" : "steps"}
            </span>
          </button>
        )}

        {!foldUpcoming &&
          upcomingSteps.map((step) => (
            <div key={step.id} className="flex h-[31px] items-center gap-2.5 text-body text-[var(--eh-text-faint)]">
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
        className={cn("h-4 w-4 shrink-0 text-[var(--eh-text-faint)]", step.kind === "running" && "animate-spin motion-reduce:animate-none")}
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
        <Icon name={open ? "chevron-down" : "chevron-right"} className="h-4 w-4 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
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
function UserBubble({ text, onOpenLink }: { text: string; onOpenLink: (url: string) => void }) {
  return (
    <div className="flex flex-col items-end">
      <div className="max-w-[420px] rounded-[18px] bg-[var(--eh-bubble-mine)] px-4 py-[11px] text-chat leading-[1.5] text-[var(--eh-text)]">
        <Markdown source={text} onOpenLink={onOpenLink} />
      </div>
    </div>
  );
}

/** A teammate's turn: its tile, its name with where and when, its words, then anything it carries (a plan, its steps). */
function ThreadTurn({
  message,
  teammate,
  action,
  onOpenLink,
  children,
}: {
  message: ThreadMessageView;
  teammate?: string | null;
  action?: ReactNode;
  onOpenLink: (url: string) => void;
  children?: ReactNode;
}) {
  const meta = [message.role, message.place, message.time].filter((part) => Boolean(part && part.trim())).join(" · ");
  return (
    <div className="flex gap-[13px]">
      <TurnAvatar name={teammate ?? message.author} isLead={message.role === "Lead"} />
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
        {children}
      </div>
    </div>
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

/** Single-pane open thread view covering Live Working Task (`RC2`), Waiting on You (`RC3`), and Discussion (`RC4`). */
export function ThreadDetailView({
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
}: ThreadDetailViewProps) {
  const w1 = layout === "w1";
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const approvals = useWorkspace((s) => s.state?.approvals);
  const { pushToast } = useToast();
  const edits = useRoomPreviewEdits(roomId);

  const [fetchedTask, setFetchedTask] = useState<TaskPage | null>(null);
  const [fetchedMsgs, setFetchedMsgs] = useState<ChatMsg[] | null>(null);
  const [fetchedTools, setFetchedTools] = useState<ThreadToolStepView[]>([]);
  const [draft, setDraft] = useState("");
  const [pendingFiles, setPendingFiles] = useState<ChatFile[]>([]);
  const [sending, setSending] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [deciding, setDeciding] = useState(false);
  const [postSummary, setPostSummary] = useState(true);
  const [postingResolution, setPostingResolution] = useState(false);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const threadRoomId = fetchedTask?.threadRoom ?? thread.roomId ?? null;

  useEffect(() => {
    setDraft("");
    setPendingFiles([]);
    setPostSummary(true);
    setFetchedTask(null);
    setFetchedMsgs(null);
    setFetchedTools([]);
  }, [thread.id]);

  // Hydrate live thread details (task plan, history, bounded room messages, session transcript).
  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") return undefined;
    let cancelled = false;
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
    if (thread.sessionId) {
      client
        .sessionTranscript(thread.sessionId, { after: 0, limit: 40 })
        .then((tr) => {
          if (!cancelled && Array.isArray(tr.events)) setFetchedTools(sessionStepsToTools(tr.events));
        })
        .catch(() => undefined);
    }
    return () => {
      cancelled = true;
    };
  }, [connectionMode, roomId, store, thread.roomId, thread.sessionId, thread.taskId]);

  const effectivePlanSteps = useMemo<ThreadPlanStepView[]>(() => {
    if (thread.kind === "discussion") return [];
    if (fetchedTask?.fullPlan?.steps?.length) return planStepsToViews(fetchedTask.fullPlan.steps);
    return thread.planSteps ?? [];
  }, [fetchedTask, thread.kind, thread.planSteps]);

  const matchingApproval = useMemo(() => {
    if (!approvals?.length || thread.taskId == null) return null;
    return approvals.find((a) => a.state === "pending" && a.task === thread.taskId) ?? null;
  }, [approvals, thread.taskId]);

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
    if (fetchedTask?.decision) {
      return {
        question: fetchedTask.decision.question,
        context: fetchedTask.decision.context ?? null,
        refLabel: thread.prNumber != null ? `PR #${thread.prNumber}` : null,
        options: fetchedTask.decision.options.length > 0 ? fetchedTask.decision.options : ["Approve", "Ask for changes"],
      };
    }
    return thread.group === "waiting" ? (thread.decision ?? null) : null;
  }, [edits.answeredDecisions, fetchedTask, matchingApproval, thread.decision, thread.group, thread.id, thread.prNumber]);

  const effectiveGroup = thread.group;
  const isWorking = effectiveGroup === "working";
  const isWaiting = effectiveGroup === "waiting";
  const isDiscussion = thread.kind === "discussion" && effectivePlanSteps.length === 0;

  const messages = useMemo(() => {
    if (fetchedMsgs && fetchedMsgs.length > 0) {
      return fetchedMsgs.map((m) => ({
        id: String(m.id),
        mine: m.mine,
        author: m.mine ? "You" : thread.workerName || "OpenSecond",
        role: m.mine ? null : null,
        place: null,
        time: m.time,
        text: m.text,
        refs: undefined,
      }));
    }
    return thread.messages ?? [];
  }, [fetchedMsgs, thread.messages, thread.workerName]);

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

  const handleStop = async () => {
    if (stopping) return;
    setStopping(true);
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          stoppedThreadIds: [...prev.stoppedThreadIds, thread.id],
        }));
        pushToast({ title: "Stopped worker", description: thread.title, tone: "info" });
        return;
      }
      if (thread.taskId != null) await client.applySettings({ taskStop: thread.taskId });
      else if (thread.sessionId) await client.stopSession(thread.sessionId);
      onRefreshThreads?.();
      pushToast({ title: "Stopped worker", description: thread.title, tone: "info" });
    } catch (err) {
      pushToast({ title: "Could not stop", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setStopping(false);
    }
  };

  const handleDecision = async (choice: string, index: number) => {
    if (!decision || deciding) return;
    setDeciding(true);
    const summaryText = `**${thread.title}** — ${choice}${thread.prNumber != null ? ` (PR #${thread.prNumber})` : ""}.`;
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          answeredDecisions: { ...prev.answeredDecisions, [thread.id]: choice },
          repliesByThread: {
            ...prev.repliesByThread,
            [thread.id]: [
              ...(prev.repliesByThread[thread.id] ?? []),
              {
                id: `dec-${Date.now()}`,
                mine: true,
                author: "Alex",
                time: "just now",
                text: choice,
              },
            ],
          },
        }));
        if (postSummary) appendParentChannelMessage(summaryText);
        pushToast({ title: choice, description: thread.title, tone: "success" });
        return;
      }
      if (decision.approvalId != null && decision.approvalPayloadHash) {
        await client.decideApproval(decision.approvalId, index === 0 ? "approve" : "reject", decision.approvalPayloadHash);
      } else if (thread.taskId != null) {
        await client.applySettings({ taskDecide: thread.taskId, choice });
      }
      if (postSummary) {
        await client.postTalk({ room: roomId, text: summaryText, files: [] });
        await store
          .getState()
          .refreshRoomState(roomId)
          .catch(() => undefined);
      }
      onRefreshThreads?.();
      pushToast({ title: choice, description: thread.title, tone: "success" });
    } catch (err) {
      pushToast({ title: "Action failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setDeciding(false);
    }
  };

  const handlePostResolution = async () => {
    if (postingResolution) return;
    setPostingResolution(true);
    const summary = thread.consensusSummary ?? `${thread.title} — agreed in thread.`;
    const channelText = `**${thread.title}** — ${summary}`;
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        appendParentChannelMessage(channelText);
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          postedResolutionIds: [...prev.postedResolutionIds, thread.id],
          facts: [
            {
              id: `mem-${Date.now()}`,
              category: "decisions",
              title: thread.title,
              text: summary,
              source: `Saved from ${thread.title}`,
              updated: new Date().toISOString(),
            },
            ...(prev.facts ?? []),
          ],
        }));
        pushToast({ title: `Posted to #${parentRoomName}`, description: "Saved decision to channel memory.", tone: "success" });
        return;
      }
      await client.postTalk({ room: roomId, text: channelText, files: [] });
      await client
        .applySettings({
          factSet: {
            category: "decisions",
            title: thread.title,
            text: summary,
            project: parentRoomName,
          },
        })
        .catch(() => undefined);
      patchRoomPreviewEdits(roomId, (prev) => ({
        ...prev,
        postedResolutionIds: [...prev.postedResolutionIds, thread.id],
      }));
      await store
        .getState()
        .refreshRoomState(roomId)
        .catch(() => undefined);
      pushToast({ title: `Posted to #${parentRoomName}`, description: "Saved decision to channel memory.", tone: "success" });
    } catch (err) {
      pushToast({ title: "Could not post summary", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setPostingResolution(false);
    }
  };

  const handleAttachFiles = async (files: FileList | null) => {
    if (!files || files.length === 0) return;
    const client = store.getState().getClient();
    for (const file of Array.from(files)) {
      if (!client || connectionMode === "preview") {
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
        pushToast({ title: "Upload failed", description: err instanceof Error ? err.message : file.name, tone: "danger" });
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
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          repliesByThread: {
            ...prev.repliesByThread,
            [thread.id]: [
              ...(prev.repliesByThread[thread.id] ?? []),
              {
                id: `reply-${Date.now()}`,
                mine: true,
                author: "Alex",
                time: "just now",
                text,
              },
            ],
          },
        }));
        return;
      }
      if (threadRoomId != null && (isWorking || thread.taskId != null)) {
        await client.steerThread(threadRoomId, { text, files: filesToSend });
      } else if (thread.taskId != null) {
        await client.messageTask(thread.taskId, { text, files: filesToSend });
      } else if (threadRoomId != null) {
        await client.postTalk({ room: threadRoomId, text, files: filesToSend });
      } else if (thread.sessionId) {
        await client.sendToSession(thread.sessionId, text, filesToSend);
      } else {
        await client.steerThread(roomId, { text, files: filesToSend });
      }
      onRefreshThreads?.();
    } catch (err) {
      setDraft(text);
      setPendingFiles(filesToSend);
      pushToast({ title: "Could not send", description: err instanceof Error ? err.message : "Error", tone: "danger" });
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
    (effectivePlanSteps.length > 0 || (thread.milestones?.length ?? 0) > 0 || activeTools.length > 0 || Boolean(thread.activeHeadline));
  const openingDiscussionMsg = isDiscussion ? messages[0] : undefined;
  const discussionReplies = isDiscussion ? messages.slice(1) : [];

  return (
    <div data-testid="thread-detail-view" className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      {/* One clean header line: close (or back), the title and where it stands, then expand, and the look switch on its own pane. */}
      <header
        className={cn(
          "flex shrink-0 items-center gap-2.5 border-b border-[var(--eh-border-subtle)]",
          w1 ? "h-[60px] pr-[18px] pl-6" : "h-[60px] pr-3 pl-4",
        )}
      >
        <IconButton
          size="sm"
          variant="ghost"
          data-testid="thread-back-btn"
          aria-label={w1 ? "Close thread" : "Back to threads"}
          className="-ml-2"
          icon={<Icon name={w1 ? "x" : "chevron-left"} className="h-4 w-4" />}
          onClick={onBack}
        />
        <div className="flex min-w-0 flex-1 items-center gap-2">
          <span className="truncate text-header font-semibold tracking-[-0.015em] text-[var(--eh-text)]">{thread.title}</span>
          {isWorking && (
            <span className="inline-flex shrink-0 items-center gap-[7px] text-list text-[var(--eh-text-faint)]">
              <span aria-hidden="true" className="h-[7px] w-[7px] rounded-full bg-[var(--eh-success)]" />
              <span>Working</span>
            </span>
          )}
          {isWaiting && (
            <span className="inline-flex shrink-0 items-center gap-[7px] text-list text-[var(--eh-text-faint)]">
              <span aria-hidden="true" className="h-[7px] w-[7px] rounded-full bg-[var(--eh-sun)]" />
              <span>Waiting on you</span>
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
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <IconButton
            size="sm"
            variant="ghost"
            data-testid="sidebar-expand-toggle"
            aria-label={expanded ? "Restore sidebar width" : w1 ? "Full width" : "Expand sidebar"}
            tooltip={expanded ? "Restore width" : w1 ? "Full width" : "Expand"}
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
                        id: "open-full",
                        label: "Open full task page",
                        icon: <Icon name="external-link" className="h-3.5 w-3.5" />,
                        onSelect: () => store.getState().navigate({ kind: "task", taskId: thread.taskId! }),
                      },
                    ]
                  : []),
                {
                  id: "toggle-resolved",
                  label: effectiveGroup === "resolved" ? "Reopen thread" : "Mark resolved",
                  icon: <Icon name="check-circle" className="h-3.5 w-3.5" />,
                  onSelect: () => {
                    patchRoomPreviewEdits(roomId, (prev) =>
                      effectiveGroup === "resolved"
                        ? {
                            ...prev,
                            resolvedThreadIds: prev.resolvedThreadIds.filter((id) => id !== thread.id),
                            reopenedThreadIds: [...prev.reopenedThreadIds, thread.id],
                          }
                        : {
                            ...prev,
                            reopenedThreadIds: prev.reopenedThreadIds.filter((id) => id !== thread.id),
                            resolvedThreadIds: [...prev.resolvedThreadIds, thread.id],
                          },
                    );
                    pushToast({
                      title: effectiveGroup === "resolved" ? "Thread reopened" : "Thread resolved",
                      tone: "info",
                    });
                  },
                },
                { kind: "separator", id: "sep" },
                {
                  id: "close-sidebar",
                  label: "Close sidebar",
                  icon: <Icon name="x" className="h-3.5 w-3.5" />,
                  onSelect: onCloseSidebar,
                },
              ]}
              trigger={({ toggle, ...aria }) => (
                <IconButton
                  size="sm"
                  variant="ghost"
                  data-testid="thread-menu-trigger"
                  aria-label="Thread actions"
                  icon={<Icon name="more-horizontal" className="h-3.5 w-3.5" />}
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

      {/* Scrollable thread conversation stream */}
      <div className="min-h-0 flex-1 overflow-y-auto px-6 pt-6 pb-4">
        <div className="flex flex-col gap-[22px]">
          {isDiscussion ? (
            <>
              {openingDiscussionMsg &&
                (openingDiscussionMsg.mine ? (
                  <UserBubble text={openingDiscussionMsg.text} onOpenLink={onOpenExternal} />
                ) : (
                  <ThreadTurn message={openingDiscussionMsg} onOpenLink={onOpenExternal} />
                ))}

              {discussionReplies.length > 0 && (
                <div className="text-meta text-[var(--eh-text-faint)]">
                  {thread.repliesCount} {thread.repliesCount === 1 ? "reply" : "replies"}
                </div>
              )}

              {discussionReplies.map((reply) =>
                reply.mine ? (
                  <UserBubble key={reply.id} text={reply.text} onOpenLink={onOpenExternal} />
                ) : (
                  <ThreadTurn key={reply.id} message={reply} onOpenLink={onOpenExternal} />
                ),
              )}
            </>
          ) : (
            <>
              {/* Prompt bubble */}
              {firstUserMsg && <UserBubble text={firstUserMsg.text} onOpenLink={onOpenExternal} />}

              {/* Working (W1.2): the teammate's turn carries its plan and what it is doing now. */}
              {isWorking && hasWorkerActivity && (
                <ThreadTurn
                  message={
                    workerMsgs[0] ?? {
                      id: "worker",
                      mine: false,
                      author: thread.workerName || "Coding Worker",
                      place: thread.workerPlace,
                      time: "",
                      text: thread.activeHeadline ?? "",
                    }
                  }
                  teammate={thread.teammate ?? thread.workerName}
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
                  <div className="mt-3">
                    <InlinePlanBlock
                      steps={effectivePlanSteps}
                      isWorking={true}
                      threadKey={thread.id}
                      summaryNote={thread.planSummaryNote}
                      durationLabel={thread.planDurationLabel}
                      onOpenExternal={onOpenExternal}
                    />
                  </div>
                  {((thread.milestones?.length ?? 0) > 0 || activeTools.length > 0 || (workerMsgs[0] && thread.activeHeadline)) && (
                    <div className="mt-4 grid">
                      {(thread.milestones ?? []).map((ms) => (
                        <MilestoneRow key={ms.id} milestone={ms} />
                      ))}
                      {workerMsgs[0] && thread.activeHeadline && (
                        <div className="flex h-[31px] items-center gap-2.5 text-tab font-medium text-[var(--eh-text)]">
                          <span aria-hidden="true" className="ml-1 h-[7px] w-[7px] shrink-0 rounded-full bg-[var(--eh-success)]" />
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

              {/* Waiting / Resolved: the plan folded above the teammate's summary */}
              {!isWorking && effectivePlanSteps.length > 0 && (
                <InlinePlanBlock
                  steps={effectivePlanSteps}
                  isWorking={false}
                  threadKey={thread.id}
                  summaryNote={thread.planSummaryNote}
                  durationLabel={thread.planDurationLabel}
                  onOpenExternal={onOpenExternal}
                />
              )}

              {/* The teammate's other turns */}
              {(isWorking && hasWorkerActivity ? workerMsgs.slice(1) : workerMsgs).map((msg) => (
                <ThreadTurn key={msg.id} message={msg} teammate={thread.teammate ?? msg.author} onOpenLink={onOpenExternal} />
              ))}

              {/* Any extra user follow-ups after the opening bubble */}
              {messages
                .filter((m) => m.mine && m.id !== firstUserMsg?.id)
                .map((msg) => (
                  <UserBubble key={msg.id} text={msg.text} onOpenLink={onOpenExternal} />
                ))}

              {/* ONE bordered Waiting on you callout (RC3) */}
              {isWaiting && decision && (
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

      {/* Discussion resolution bar (RC4) */}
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

      {/* Bottom thread composer: the warm paper pill of the chat, with what you send queued after the step at work. */}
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
    </div>
  );
}
