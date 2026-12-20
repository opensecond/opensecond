import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { ChatFile, ChatMsg, SessionStep, TaskPage } from "@/api/types.ts";
import { Button, Checkbox, DropdownMenu, Icon, IconButton, LivingEmberMark, Markdown, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { patchRoomPreviewEdits, useRoomPreviewEdits } from "./roomSidebarStore.ts";
import {
  planStepsToViews,
  type ChannelThreadItem,
  type ThreadDecisionView,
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
}

function WorkerInitial({ name }: { name: string }) {
  const letter = name.trim().charAt(0).toUpperCase() || "A";
  return (
    <span
      aria-hidden="true"
      className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-[5px] bg-[var(--eh-soft-2)] text-micro font-semibold text-[var(--eh-text)]"
    >
      {letter}
    </span>
  );
}

function AgentAvatar({ name, isLead }: { name: string; isLead?: boolean }) {
  if (isLead) {
    return (
      <span className="inline-flex h-5 w-5 shrink-0 items-center justify-center">
        <LivingEmberMark size={18} state="idle" />
      </span>
    );
  }
  const letter = name.trim().charAt(0).toUpperCase() || "A";
  return (
    <span
      aria-hidden="true"
      className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-[5px] bg-[var(--eh-soft-2)] text-micro font-semibold text-[var(--eh-text-muted)]"
    >
      {letter}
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
  const displayedStepCount = isWorking && activeStep != null ? doneCount + 1 : doneCount;
  const totalCount = steps.length;
  const progressPct = totalCount > 0 ? Math.min(100, Math.round((displayedStepCount / totalCount) * 100)) : 0;

  if (!planOpen) {
    return (
      <button
        type="button"
        data-testid="inline-plan-collapsed"
        aria-expanded={false}
        onClick={() => setPlanOpen(true)}
        className="flex w-full items-center justify-between gap-2 rounded-[var(--eh-radius-row)] py-1 text-left text-caption text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
      >
        <span className="flex min-w-0 items-center gap-1.5">
          <Icon name="chevron-right" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
          <span className="font-medium text-[var(--eh-text)]">Plan</span>
          <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
            ·
          </span>
          <span className="tabular-nums">
            {displayedStepCount} of {totalCount} steps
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
        {durationLabel && <span className="shrink-0 tabular-nums text-[var(--eh-text-faint)]">{durationLabel}</span>}
      </button>
    );
  }

  const foldEarlier = doneSteps.length > 3 && !showEarlierDone;
  const hiddenDoneCount = foldEarlier ? doneSteps.length - 3 : 0;
  const visibleDoneSteps = foldEarlier ? doneSteps.slice(-3) : doneSteps;

  return (
    <div data-testid="inline-plan-expanded" aria-expanded={true} className="flex flex-col gap-1.5">
      <button
        type="button"
        data-testid="inline-plan-toggle"
        aria-expanded={true}
        onClick={() => setPlanOpen(false)}
        className="flex w-full items-center gap-2 py-0.5 text-left text-caption"
      >
        <Icon name="chevron-down" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
        <span className="text-[var(--eh-text-muted)]">Plan</span>
        <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
          ·
        </span>
        <span className="font-medium tabular-nums text-[var(--eh-text)]">
          {displayedStepCount} of {totalCount} steps
        </span>
        <span className="ml-1 h-[2px] w-20 overflow-hidden rounded-full bg-[var(--eh-border-subtle)]">
          <span
            className="block h-full rounded-full bg-[var(--eh-text)] transition-[width] duration-300"
            style={{ width: `${Math.max(progressPct, displayedStepCount > 0 ? 4 : 0)}%` }}
          />
        </span>
      </button>

      <div className="ml-1.5 flex flex-col gap-1 pl-2.5">
        {hiddenDoneCount > 0 && (
          <button
            type="button"
            data-testid="inline-plan-earlier-toggle"
            onClick={() => setShowEarlierDone(true)}
            className="flex items-center gap-1.5 py-0.5 text-left text-caption text-[var(--eh-text-faint)] transition-colors hover:text-[var(--eh-text-muted)]"
          >
            <Icon name="chevron-right" className="h-3 w-3 shrink-0" aria-hidden="true" />
            <span>
              {hiddenDoneCount} earlier {hiddenDoneCount === 1 ? "step" : "steps"} done
            </span>
          </button>
        )}

        {visibleDoneSteps.map((step) => (
          <div key={step.id} className="flex items-center justify-between gap-2 py-0.5 text-caption">
            <span className="flex min-w-0 items-center gap-2 text-[var(--eh-text-muted)]">
              <Icon name="check" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
              <span className="truncate">{step.title}</span>
            </span>
            {step.linkLabel && step.linkUrl && (
              <button
                type="button"
                onClick={() => onOpenExternal(step.linkUrl!)}
                className="inline-flex shrink-0 items-center gap-0.5 text-micro text-[var(--eh-text-faint)] underline-offset-2 transition-colors hover:text-[var(--eh-text)] hover:underline"
              >
                <span>{step.linkLabel}</span>
                <span aria-hidden="true">↗</span>
              </button>
            )}
          </div>
        ))}

        {activeStep && (
          <div className="flex items-center gap-2 py-0.5 text-caption font-medium text-[var(--eh-text)]">
            <Icon
              name="circle-dashed"
              className="h-3 w-3 shrink-0 animate-[spin_6s_linear_infinite] text-[var(--eh-text-muted)]"
              aria-hidden="true"
            />
            <span className="truncate">{activeStep.title}</span>
          </div>
        )}

        {upcomingSteps.length > 0 && !showUpcoming && (
          <button
            type="button"
            data-testid="inline-plan-upcoming-toggle"
            onClick={() => setShowUpcoming(true)}
            className="flex items-center gap-1.5 py-0.5 text-left text-caption text-[var(--eh-text-faint)] transition-colors hover:text-[var(--eh-text-muted)]"
          >
            <Icon name="chevron-right" className="h-3 w-3 shrink-0" aria-hidden="true" />
            <span>
              {upcomingSteps.length} upcoming {upcomingSteps.length === 1 ? "step" : "steps"}
            </span>
          </button>
        )}

        {showUpcoming &&
          upcomingSteps.map((step) => (
            <div key={step.id} className="flex items-center gap-2 py-0.5 text-caption text-[var(--eh-text-faint)]">
              <Icon
                name={step.state === "blocked" ? "alert-circle" : "circle"}
                className={cn("h-3 w-3 shrink-0", step.state === "blocked" && "text-[var(--eh-warn)]")}
                aria-hidden="true"
              />
              <span className="truncate">{step.title}</span>
            </div>
          ))}
      </div>
    </div>
  );
}

function ToolStepRow({ step }: { step: ThreadToolStepView }) {
  return (
    <div className="flex items-center justify-between gap-2 py-0.5 text-caption">
      <span className="flex min-w-0 items-center gap-2">
        {step.kind === "edit" ? (
          <Icon name="file-text" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
        ) : step.kind === "command" ? (
          <Icon name="terminal" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
        ) : step.kind === "running" ? (
          <Icon
            name="circle-dashed"
            className="h-3.5 w-3.5 shrink-0 animate-[spin_6s_linear_infinite] text-[var(--eh-text-faint)]"
            aria-hidden="true"
          />
        ) : (
          <Icon name="info" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
        )}
        <span
          className={cn(
            "truncate",
            step.kind === "command" && "font-mono text-micro text-[var(--eh-text-muted)]",
            step.kind === "edit" && "text-[var(--eh-text)]",
            step.kind === "running" && "text-[var(--eh-text-muted)]",
            step.kind === "info" && "text-[var(--eh-text-muted)]",
          )}
        >
          {step.label}
        </span>
      </span>
      <span className="flex shrink-0 items-center gap-1.5 text-micro tabular-nums">
        {typeof step.added === "number" && step.added > 0 && <span className="text-[var(--eh-success-text)]">+{step.added}</span>}
        {typeof step.removed === "number" && step.removed > 0 && <span className="text-[var(--eh-danger-text)]">-{step.removed}</span>}
        {step.passed && <Icon name="check" className="h-3 w-3 text-[var(--eh-success)]" aria-hidden="true" />}
        {step.durationLabel && <span className="text-[var(--eh-text-faint)]">{step.durationLabel}</span>}
      </span>
    </div>
  );
}

function MilestoneRow({ milestone }: { milestone: ThreadMilestoneView }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="flex flex-col gap-1">
      <button
        type="button"
        data-testid={`thread-milestone-${milestone.id}`}
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center justify-between gap-2 py-0.5 text-left text-caption text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
      >
        <span className="flex min-w-0 items-center gap-1.5">
          <Icon
            name={open ? "chevron-down" : "chevron-right"}
            className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]"
            aria-hidden="true"
          />
          <span className="truncate">{milestone.title}</span>
        </span>
        {milestone.durationLabel && <span className="shrink-0 tabular-nums text-[var(--eh-text-faint)]">{milestone.durationLabel}</span>}
      </button>
      {open && (
        <div className="ml-4 flex flex-col gap-0.5">
          {milestone.steps.map((s) => (
            <ToolStepRow key={s.id} step={s} />
          ))}
        </div>
      )}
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
}: ThreadDetailViewProps) {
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

  const placeholder = isWorking ? "Steer this thread or add a note…" : isWaiting ? "Reply or request changes…" : "Reply to this thread…";

  const firstUserMsg = !isDiscussion ? messages.find((m) => m.mine) : undefined;
  const workerMsgs = !isDiscussion ? messages.filter((m) => !m.mine) : [];
  const hasWorkerActivity =
    !isDiscussion &&
    (effectivePlanSteps.length > 0 || (thread.milestones?.length ?? 0) > 0 || activeTools.length > 0 || Boolean(thread.activeHeadline));
  const openingDiscussionMsg = isDiscussion ? messages[0] : undefined;
  const discussionReplies = isDiscussion ? messages.slice(1) : [];

  return (
    <div data-testid="thread-detail-view" className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      {/* Single-line clean thread header — NO pinned top Plan bar */}
      <header className="flex h-[46px] shrink-0 items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-3">
        <div className="flex min-w-0 items-center gap-1.5">
          <IconButton
            size="sm"
            variant="ghost"
            data-testid="thread-back-btn"
            aria-label="Back to threads"
            icon={<Icon name="chevron-left" className="h-4 w-4" />}
            onClick={onBack}
          />
          <span className="truncate text-list font-semibold text-[var(--eh-text)]">{thread.title}</span>
          {isWorking && (
            <span className="inline-flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
              <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                ·
              </span>
              <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />
              <span>Working</span>
              {thread.prNumber != null && (
                <>
                  <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                    ·
                  </span>
                  <span className="tabular-nums text-[var(--eh-text-faint)]">{`#${thread.prNumber}`}</span>
                </>
              )}
            </span>
          )}
          {isWaiting && (
            <span className="inline-flex shrink-0 items-center gap-1.5 text-caption">
              <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                ·
              </span>
              <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-warn)]" />
              <span className="text-[var(--eh-warn-text)]">Waiting on you</span>
              {thread.prNumber != null && (
                <>
                  <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                    ·
                  </span>
                  <span className="tabular-nums text-[var(--eh-text-faint)]">{`#${thread.prNumber}`}</span>
                </>
              )}
            </span>
          )}
          {isDiscussion && (
            <span className="inline-flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-faint)]">
              <span aria-hidden="true">·</span>
              <span>
                {thread.repliesCount} {thread.repliesCount === 1 ? "reply" : "replies"}
              </span>
              <span aria-hidden="true">·</span>
              <span className="truncate">in #{parentRoomName}</span>
            </span>
          )}
          {effectiveGroup === "resolved" && !isDiscussion && (
            <span className="inline-flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-faint)]">
              <span aria-hidden="true">·</span>
              <span>Resolved</span>
              {thread.prNumber != null && (
                <>
                  <span aria-hidden="true">·</span>
                  <span className="tabular-nums">{`#${thread.prNumber}`}</span>
                </>
              )}
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-0.5">
          <IconButton
            size="sm"
            variant="ghost"
            data-testid="sidebar-expand-toggle"
            aria-label={expanded ? "Restore sidebar width" : "Expand sidebar"}
            tooltip={expanded ? "Restore width" : "Expand"}
            icon={<Icon name={expanded ? "minimize" : "maximize"} className="h-3.5 w-3.5" />}
            onClick={onToggleExpand}
          />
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
          {linuxControls}
        </div>
      </header>

      {/* Scrollable thread conversation stream */}
      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-4">
        <div className="flex flex-col gap-4">
          {isDiscussion ? (
            <>
              {openingDiscussionMsg && (
                <div className="flex flex-col gap-1.5">
                  <div className="flex items-center gap-2">
                    <AgentAvatar name={openingDiscussionMsg.author} isLead={openingDiscussionMsg.role === "Lead"} />
                    <span className="text-list font-semibold text-[var(--eh-text)]">{openingDiscussionMsg.author}</span>
                    {openingDiscussionMsg.role && (
                      <span className="rounded-[4px] bg-[var(--eh-soft-1)] px-1.5 py-0.5 text-micro text-[var(--eh-text-muted)]">
                        {openingDiscussionMsg.role}
                      </span>
                    )}
                    <span className="text-micro tabular-nums text-[var(--eh-text-faint)]">{openingDiscussionMsg.time}</span>
                  </div>
                  <div className="pl-7 text-chat text-[var(--eh-text)]">
                    <Markdown source={openingDiscussionMsg.text} onOpenLink={onOpenExternal} />
                  </div>
                </div>
              )}

              {discussionReplies.length > 0 && (
                <div className="pt-1 text-micro text-[var(--eh-text-faint)]">
                  {thread.repliesCount} {thread.repliesCount === 1 ? "reply" : "replies"}
                </div>
              )}

              {discussionReplies.map((reply) => (
                <div key={reply.id} className="flex flex-col gap-1.5">
                  {reply.mine ? (
                    <div className="ml-auto max-w-[82%] rounded-[var(--eh-radius-bubble)] border border-[var(--eh-bubble-mine-edge)] bg-[var(--eh-bubble-mine)] px-3.5 py-2 text-chat text-[var(--eh-text)]">
                      <Markdown source={reply.text} onOpenLink={onOpenExternal} />
                    </div>
                  ) : (
                    <>
                      <div className="flex items-center gap-2">
                        <AgentAvatar name={reply.author} isLead={reply.role === "Lead"} />
                        <span className="text-list font-semibold text-[var(--eh-text)]">{reply.author}</span>
                        {reply.role && (
                          <span className="rounded-[4px] bg-[var(--eh-soft-1)] px-1.5 py-0.5 text-micro text-[var(--eh-text-muted)]">
                            {reply.role}
                          </span>
                        )}
                        <span className="text-micro tabular-nums text-[var(--eh-text-faint)]">{reply.time}</span>
                      </div>
                      <div className="pl-7 text-chat text-[var(--eh-text)]">
                        <Markdown source={reply.text} onOpenLink={onOpenExternal} />
                      </div>
                    </>
                  )}
                </div>
              ))}
            </>
          ) : (
            <>
              {/* Prompt bubble */}
              {firstUserMsg && (
                <div className="flex flex-col items-end gap-1">
                  <div className="max-w-[82%] rounded-[var(--eh-radius-bubble)] border border-[var(--eh-bubble-mine-edge)] bg-[var(--eh-bubble-mine)] px-3.5 py-2.5 text-chat text-[var(--eh-text)]">
                    <Markdown source={firstUserMsg.text} onOpenLink={onOpenExternal} />
                  </div>
                  <span className="text-micro tabular-nums text-[var(--eh-text-faint)]">
                    {firstUserMsg.author} · {firstUserMsg.time}
                  </span>
                </div>
              )}

              {/* Working task layout (RC2): Inline Plan expanded inside worker turn + flat tool steps */}
              {isWorking && hasWorkerActivity && (
                <div className="flex flex-col gap-2">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-2">
                      <WorkerInitial name={thread.workerName || "Coding Worker"} />
                      <span className="truncate text-list font-semibold text-[var(--eh-text)]">{thread.workerName || "Coding Worker"}</span>
                      {thread.workerPlace && (
                        <span className="truncate text-caption text-[var(--eh-text-faint)]">{thread.workerPlace}</span>
                      )}
                    </div>
                    <button
                      type="button"
                      data-testid="thread-stop-btn"
                      disabled={stopping}
                      onClick={() => {
                        handleStop().catch(() => undefined);
                      }}
                      className="inline-flex shrink-0 items-center gap-1.5 rounded-[var(--eh-radius-sm)] px-2 py-1 text-caption text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)] disabled:opacity-50"
                    >
                      <span aria-hidden="true" className="h-1.5 w-1.5 rounded-[1px] bg-current" />
                      <span>Stop</span>
                    </button>
                  </div>

                  {/* Delicate 1px vertical guide */}
                  <div className="ml-2.5 flex flex-col gap-3 border-l border-[var(--eh-border-subtle)] pl-4">
                    <InlinePlanBlock
                      steps={effectivePlanSteps}
                      isWorking={true}
                      threadKey={thread.id}
                      summaryNote={thread.planSummaryNote}
                      durationLabel={thread.planDurationLabel}
                      onOpenExternal={onOpenExternal}
                    />

                    {(thread.milestones ?? []).map((ms) => (
                      <MilestoneRow key={ms.id} milestone={ms} />
                    ))}

                    {(thread.activeHeadline || activeTools.length > 0) && (
                      <div className="flex flex-col gap-1.5">
                        {thread.activeHeadline && (
                          <div className="flex items-center gap-2 text-caption font-medium text-[var(--eh-text)]">
                            <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />
                            <span>{thread.activeHeadline}</span>
                          </div>
                        )}
                        <div className="flex flex-col gap-1 pl-0.5">
                          {activeTools.map((step) => (
                            <ToolStepRow key={step.id} step={step} />
                          ))}
                        </div>
                      </div>
                    )}
                  </div>
                </div>
              )}

              {/* Waiting / Resolved layout (RC3): Collapsed inline plan above worker summary */}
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

              {/* Worker summary / replies */}
              {workerMsgs.map((msg) => (
                <div key={msg.id} className="flex flex-col gap-2">
                  <div className="flex items-center gap-2">
                    <WorkerInitial name={msg.author} />
                    <span className="text-list font-semibold text-[var(--eh-text)]">{msg.author}</span>
                    {msg.place && <span className="text-caption text-[var(--eh-text-faint)]">{msg.place}</span>}
                    <span className="text-micro tabular-nums text-[var(--eh-text-faint)]">{msg.time}</span>
                  </div>
                  <div className="pl-7 text-chat text-[var(--eh-text)]">
                    <Markdown source={msg.text} onOpenLink={onOpenExternal} />
                    {msg.refs && msg.refs.length > 0 && (
                      <div className="mt-2.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-caption text-[var(--eh-text-faint)]">
                        {msg.refs.map((ref, idx) => (
                          <span key={`${ref.label}-${idx}`} className="inline-flex items-center gap-1.5">
                            {idx > 0 && <span aria-hidden="true">·</span>}
                            {ref.url ? (
                              <button
                                type="button"
                                onClick={() => onOpenExternal(ref.url!)}
                                className="inline-flex items-center gap-1 transition-colors hover:text-[var(--eh-text)]"
                              >
                                {ref.kind === "pr" && <Icon name="git-branch" className="h-3 w-3" aria-hidden="true" />}
                                <span>{ref.label}</span>
                                {ref.external && <span aria-hidden="true">↗</span>}
                              </button>
                            ) : (
                              <span className="inline-flex items-center gap-1">
                                <span>{ref.label}</span>
                                {ref.external && <span aria-hidden="true">↗</span>}
                              </span>
                            )}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
              ))}

              {/* Any extra user follow-ups after the opening bubble */}
              {messages
                .filter((m) => m.mine && m.id !== firstUserMsg?.id)
                .map((msg) => (
                  <div key={msg.id} className="flex flex-col items-end gap-1">
                    <div className="max-w-[82%] rounded-[var(--eh-radius-bubble)] border border-[var(--eh-bubble-mine-edge)] bg-[var(--eh-bubble-mine)] px-3.5 py-2 text-chat text-[var(--eh-text)]">
                      <Markdown source={msg.text} onOpenLink={onOpenExternal} />
                    </div>
                    <span className="text-micro tabular-nums text-[var(--eh-text-faint)]">
                      {msg.author} · {msg.time}
                    </span>
                  </div>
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
                        variant={idx === 0 ? "primary" : "secondary"}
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

      {/* Bottom thread composer */}
      <div className="shrink-0 px-3 pb-3">
        <div className="flex flex-col gap-2 rounded-[var(--eh-radius-composer)] border border-[var(--eh-composer-border)] bg-[var(--eh-composer-bg)] px-3 pt-2.5 pb-2">
          {pendingFiles.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {pendingFiles.map((f, idx) => (
                <span
                  key={`${f.name}-${idx}`}
                  className="inline-flex items-center gap-1 rounded-[var(--eh-radius-sm)] bg-[var(--eh-soft-1)] px-2 py-0.5 text-micro text-[var(--eh-text-muted)]"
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
            className="w-full resize-none bg-transparent text-body text-[var(--eh-text)] placeholder:text-[var(--eh-text-faint)] focus:outline-none"
          />

          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1">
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
              <button
                type="button"
                aria-label="Attach file"
                onClick={() => fileInputRef.current?.click()}
                className="inline-flex h-7 w-7 items-center justify-center rounded-full text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
              >
                <Icon name="plus" className="h-4 w-4" aria-hidden="true" />
              </button>
            </div>

            <div className="flex items-center gap-2">
              {isWorking && <span className="text-micro text-[var(--eh-text-faint)]">Queues after step</span>}
              <button
                type="button"
                data-testid="thread-composer-send"
                aria-label="Send thread message"
                disabled={sending || (!draft.trim() && pendingFiles.length === 0)}
                onClick={() => {
                  handleSend().catch(() => undefined);
                }}
                className={cn(
                  "inline-flex h-7 w-7 items-center justify-center rounded-full transition-colors",
                  draft.trim() || pendingFiles.length > 0
                    ? "bg-[var(--eh-cta)] text-[var(--eh-cta-fg)] hover:bg-[var(--eh-cta-hover)]"
                    : "bg-[var(--eh-soft-2)] text-[var(--eh-text-faint)]",
                )}
              >
                <Icon name="arrow-up" className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
