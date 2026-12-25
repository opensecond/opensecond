import { useMemo, useState } from "react";
import type { IssueCardBlock, IssueDuplicateBlock, IssueListBlock, TaskStatus } from "@/api/types.ts";
import { CastTile, cn, useToast } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { decideIssue } from "./decideIssue.ts";
import { IssueStatusGlyph } from "./IssueIcons.tsx";
import { RING_STATE_WORDS, ringIssueStateOf, ringLiveContextOf, type RingIssueState } from "./ringsModel.ts";

function glyphStateOf(status: TaskStatus, isRunning?: boolean | null): RingIssueState | "done" {
  if (status === "waiting") return "needs";
  if (status === "working") return isRunning === true ? "moving" : "paused";
  if (status === "done" || status === "canceled") return "done";
  return "waiting";
}

function optionsOf(status: TaskStatus, decision: IssueCardBlock["decision"]) {
  if (status !== "waiting") return [];
  if (decision?.choices?.length) {
    return decision.choices.map((c, idx) => ({
      label: c.title?.trim() || c.label,
      choiceValue: c.label,
      recommended: decision.recommend === idx,
    }));
  }
  if (decision?.options?.length) {
    return decision.options.map((opt, idx) => ({
      label: opt,
      choiceValue: opt,
      recommended: decision.recommend === idx || (decision.recommend == null && idx === 0),
    }));
  }
  return [{ label: "Done", choiceValue: "Done", recommended: true }];
}

/** Inline issue card rendered in `# issues` and source chats, live-hydrated from `state.issues`. */
export function IssueCardBlockView({ block, roomId }: { block: IssueCardBlock; roomId: number }) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const liveIssue = state?.issues?.find((i) => i.id === block.taskId);
  const rooms = state?.rooms;
  const [open, setOpen] = useState(true);
  const [busy, setBusy] = useState(false);
  const liveCtx = useMemo(
    () => ringLiveContextOf({ rooms: state?.rooms, executions: state?.executions, approvals: state?.approvals }),
    [state?.approvals, state?.executions, state?.rooms],
  );

  const status: TaskStatus = liveIssue?.status ?? block.status;
  const gState = liveIssue
    ? (ringIssueStateOf(
        liveIssue,
        liveCtx.pendingApprovalTaskIds,
        liveCtx.liveRunningTaskIds,
        liveCtx.busyRooms,
        liveIssue.threadRoom ?? block.threadRoom ?? null,
      ) ?? "done")
    : glyphStateOf(status, block.isRunning);
  const title = liveIssue?.title ?? block.title;
  const decision = liveIssue?.decision ?? block.decision ?? null;
  const body =
    status === "waiting"
      ? decision?.question?.trim() || liveIssue?.action?.trim() || block.body?.trim() || ""
      : liveIssue?.live?.doing?.trim() || liveIssue?.body?.trim() || block.body?.trim() || "";
  const channelId = liveIssue?.channelId ?? block.channelId ?? null;
  const channelName = channelId != null ? rooms?.find((r) => r.id === channelId)?.name : null;
  const threadRoom = liveIssue?.threadRoom ?? block.threadRoom ?? null;
  const opts = optionsOf(status, decision);

  const handlePick = async (choice: string) => {
    if (busy) return;
    setBusy(true);
    try {
      await decideIssue(store, { taskId: block.taskId, threadRoom }, choice);
    } catch (err) {
      pushToast({
        title: "Could not save answer",
        description: err instanceof Error ? err.message : "Request failed",
        tone: "danger",
      });
    } finally {
      setBusy(false);
    }
  };

  const openInThreads = () => {
    openThreadInPane(store, { kind: "task", taskId: block.taskId, roomId });
  };

  return (
    <div
      data-testid={`issue-card-${block.taskId}`}
      className="mt-2 max-w-[480px] overflow-hidden rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)]"
    >
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="flex min-h-[44px] w-full items-center gap-2.5 px-4 py-2.5 text-left text-body transition-colors hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-offset-[-3px] focus-visible:outline-[var(--eh-focus-ring)]"
      >
        <IssueStatusGlyph state={gState} />
        <span className={cn("min-w-0 flex-1", open ? "text-chat leading-5 font-semibold" : "truncate font-medium")}>{title}</span>
        <span className="shrink-0 text-meta whitespace-nowrap text-[var(--eh-text-muted)]">{RING_STATE_WORDS[gState]}</span>
      </button>
      {open && (
        <div className="px-4 pb-3.5 pl-[42px] text-body text-[var(--eh-text-muted)]">
          {body && <p>{body}</p>}
          {gState === "needs" && opts.length > 0 && (
            <div role="group" aria-label="Answer" className="mt-3 flex flex-wrap gap-2">
              {opts.map((opt, idx) => (
                <button
                  key={opt.choiceValue}
                  type="button"
                  data-testid={`issue-card-opt-${block.taskId}-${idx}`}
                  disabled={busy}
                  onClick={() => {
                    handlePick(opt.choiceValue).catch(() => undefined);
                  }}
                  className={cn(
                    "inline-flex h-9 items-center rounded-full px-4 text-tab font-semibold whitespace-nowrap transition-colors focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
                    opt.recommended
                      ? "bg-[var(--eh-sun)] text-[var(--eh-sun-ink)] hover:bg-[var(--eh-sun-hover)]"
                      : "border border-[var(--eh-border)] text-[var(--eh-text)] hover:border-[var(--eh-border-heavy)] hover:bg-[var(--eh-nav-hover)]",
                  )}
                >
                  {opt.label}
                </button>
              ))}
            </div>
          )}
          <div className="mt-2 flex items-center justify-between gap-2 text-meta text-[var(--eh-text-faint)]">
            <span className="truncate">{[block.key, block.agentName, channelName].filter(Boolean).join(" · ")}</span>
            <button
              type="button"
              onClick={openInThreads}
              className="shrink-0 font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)] hover:underline"
            >
              Open
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

/** Inline issue list block rendered inside `# issues`. */
export function IssueListBlockView({ block, roomId }: { block: IssueListBlock; roomId: number }) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const issues = state?.issues;
  const liveCtx = useMemo(
    () => ringLiveContextOf({ rooms: state?.rooms, executions: state?.executions, approvals: state?.approvals }),
    [state?.approvals, state?.executions, state?.rooms],
  );
  const items = block.items ?? [];
  const [expandedId, setExpandedId] = useState<number | null>(() => {
    const firstNeeds = items.find((i) => i.status === "waiting");
    return (firstNeeds ?? (items.length === 1 ? items[0] : undefined))?.taskId ?? null;
  });

  return (
    <div
      data-testid="issue-list-block"
      className="mt-2 max-w-[480px] overflow-hidden rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)]"
    >
      {items.map((item, idx) => {
        const live = issues?.find((i) => i.id === item.taskId);
        const status: TaskStatus = live?.status ?? item.status;
        const gState = live
          ? (ringIssueStateOf(
              live,
              liveCtx.pendingApprovalTaskIds,
              liveCtx.liveRunningTaskIds,
              liveCtx.busyRooms,
              live.threadRoom ?? item.threadRoom ?? null,
            ) ?? "done")
          : glyphStateOf(status, item.isRunning);
        const title = live?.title ?? item.title;
        const open = expandedId === item.taskId;
        const role = castRoleFor({ id: item.assigneeAgentId ?? "main", name: item.agentName ?? "Main" });
        return (
          <div key={`${item.taskId}-${idx}`} className={cn(idx > 0 && "border-t border-[var(--eh-border-subtle)]")}>
            <button
              type="button"
              data-testid={`issue-list-item-${item.taskId}`}
              aria-expanded={open}
              onClick={() => setExpandedId(open ? null : item.taskId)}
              className="flex min-h-[44px] w-full items-center gap-2.5 px-4 py-2.5 text-left text-body transition-colors hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-offset-[-3px] focus-visible:outline-[var(--eh-focus-ring)]"
            >
              <IssueStatusGlyph state={gState} />
              <span className={cn("min-w-0 flex-1", open ? "font-semibold" : "truncate font-medium")}>{title}</span>
              <span className="shrink-0 text-meta whitespace-nowrap text-[var(--eh-text-muted)]">{RING_STATE_WORDS[gState]}</span>
              <CastTile role={role} size={22} radius={999} />
            </button>
            {open && (
              <div className="flex items-center justify-between gap-2 px-4 pb-3 pl-[42px] text-meta text-[var(--eh-text-faint)]">
                <span className="truncate">{[item.key, item.agentName].filter(Boolean).join(" · ")}</span>
                <button
                  type="button"
                  onClick={() => openThreadInPane(store, { kind: "task", taskId: item.taskId, roomId })}
                  className="shrink-0 font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)] hover:underline"
                >
                  Open issue
                </button>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

/** Inline duplicate-check prompt rendered in `# issues`. */
export function IssueDuplicateBlockView({ messageId, block, roomId }: { messageId: number; block: IssueDuplicateBlock; roomId: number }) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const [busy, setBusy] = useState(false);
  const [localResolved, setLocalResolved] = useState<{ action: string; key?: string | null } | null>(null);

  const resolvedAction = localResolved?.action ?? block.resolvedAction ?? null;
  const createdKey = localResolved?.key ?? block.createdKey ?? null;

  const resolve = async (action: "merge" | "create_new") => {
    if (busy || resolvedAction) return;
    setBusy(true);
    try {
      const client = store.getState().getClient();
      if (!client || store.getState().connectionMode === "preview") {
        setLocalResolved({ action: action === "merge" ? "merged" : "created_new" });
        return;
      }
      const res = await client.resolveIssueDuplicate({ messageId, action });
      setLocalResolved({
        action: action === "merge" ? "merged" : "created_new",
        key: res.key ?? null,
      });
      await store.getState().refreshRoomState(roomId);
    } catch (err) {
      pushToast({
        title: "Could not update issue",
        description: err instanceof Error ? err.message : "Request failed",
        tone: "danger",
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      data-testid={`issue-duplicate-${messageId}`}
      className="mt-2 max-w-[480px] rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] p-3.5"
    >
      <div className="flex items-center gap-2.5 rounded-[10px] bg-[var(--eh-pressed)] px-3 py-2.5 text-meta text-[var(--eh-text-muted)]">
        <IssueStatusGlyph state={glyphStateOf(block.existingStatus)} />
        <div className="min-w-0 flex-1">
          <div className="truncate text-tab font-semibold text-[var(--eh-text)]">{block.existingTitle}</div>
          <div className="truncate">
            {[block.existingKey, block.existingAgentName, RING_STATE_WORDS[glyphStateOf(block.existingStatus)]].filter(Boolean).join(" · ")}
          </div>
        </div>
      </div>
      {resolvedAction ? (
        <p className="mt-2.5 text-meta text-[var(--eh-text-muted)]">
          {resolvedAction === "merged"
            ? `Added to ${block.existingKey}.`
            : createdKey
              ? `Logged as ${createdKey}.`
              : "Created as a new issue."}
        </p>
      ) : (
        <div role="group" aria-label="Duplicate choice" className="mt-3 flex flex-wrap gap-2">
          <button
            type="button"
            data-testid={`issue-dup-same-${messageId}`}
            disabled={busy}
            onClick={() => {
              resolve("merge").catch(() => undefined);
            }}
            className="inline-flex h-9 items-center rounded-full bg-[var(--eh-sun)] px-4 text-tab font-semibold text-[var(--eh-sun-ink)] hover:bg-[var(--eh-sun-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
          >
            Same thing
          </button>
          <button
            type="button"
            data-testid={`issue-dup-new-${messageId}`}
            disabled={busy}
            onClick={() => {
              resolve("create_new").catch(() => undefined);
            }}
            className="inline-flex h-9 items-center rounded-full border border-[var(--eh-border)] px-4 text-tab font-semibold text-[var(--eh-text)] hover:border-[var(--eh-border-heavy)] hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
          >
            It is new
          </button>
        </div>
      )}
    </div>
  );
}
