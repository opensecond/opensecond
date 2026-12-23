import { useCallback, useEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction } from "react";
import type { Approval, ConnectionView, Decision, Issue, Project, RoomRow, WorkRow } from "@/api/types.ts";
import { Badge, Button, EmptyState, Icon, SegmentedControl, cn, useToast } from "@/design-system/index.ts";
import { isFixedCoreAction, matchConnectionForApproval } from "@/features/approvals/capabilityGate.ts";
import {
  PREVIEW_APPROVALS,
  PREVIEW_DECISIONS_BY_TASK,
  PREVIEW_ISSUES,
  PREVIEW_NEEDS_WORK,
  fireAndForget,
  formatRelativeTime,
  goalDotVar,
  todayIsoDay,
  usePhase3Client,
} from "@/features/phase3Data.ts";
import { agentTaskRoomId } from "@/features/shell/liveAgentWork.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { listSidebarRooms, roomAgent } from "@/features/shell/sidebarRooms.ts";
import { openThreadInPane, resolveTaskHostRoomId, resolveTaskThreadRoomId } from "@/features/chat/sidebar/openThread.ts";
import { sendToThread } from "@/features/chat/sidebar/sendToThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { DecisionCard } from "./DecisionCard.tsx";
import {
  buildNeedsItems,
  buildParkedProjectsSummary,
  buildSplitQueueSections,
  gateMetadata,
  getNextOpenProject,
  groupActiveProjects,
  isProjectCleared,
  type DecisionWeightFilter,
  type NeedsHorizon,
  type NeedsItem,
  type SessionHandledDecision,
} from "./needsModel.ts";
import { ProjectClosureCard } from "./ProjectClosureCard.tsx";
import { WaitingForYes } from "./WaitingForYes.tsx";
import { buildWaitingCards, fitsEditorial, type WaitingAsker } from "./waitingCards.ts";

const EMPTY_WORKING: readonly WorkRow[] = [];
const EMPTY_ISSUES: readonly Issue[] = [];
const EMPTY_PROJECTS: readonly Project[] = [];
const EMPTY_APPROVALS: readonly Approval[] = [];
const EMPTY_ROOMS: readonly RoomRow[] = [];

export interface NeedsYouPageProps {
  /** Only what this external agent waits on you for (its Space's Needs You). */
  agentId?: string;
  onOpenExternal: (url: string) => void;
}

function mutateSet(setter: Dispatch<SetStateAction<Set<string>>>, id: string, add: boolean): void {
  setter((prev) => {
    const next = new Set(prev);
    if (add) next.add(id);
    else next.delete(id);
    return next;
  });
}

const SWEEP_SHORTCUTS: ReadonlyArray<readonly [string, string]> = [
  ["A", "Approve"],
  ["S", "Skip"],
  ["L", "Later"],
  ["← →", "Navigate"],
  ["Esc", "Exit"],
];

function horizonDotColor(horizon: NeedsHorizon): string {
  switch (horizon) {
    case "blocking":
      return "var(--eh-warn)";
    case "today":
      return "var(--eh-info)";
    case "week":
      return "var(--eh-text-muted)";
    case "month":
    case "later":
      return "var(--eh-text-faint)";
  }
}

const PILL_BASE_CLS = "inline-flex h-6.5 items-center gap-1.5 border px-2.5 text-caption font-medium transition-colors";
const PILL_ACTIVE_CLS =
  "border-[var(--eh-border-heavy)] bg-[var(--eh-selected-bg)] font-semibold text-[var(--eh-text)] shadow-[var(--eh-shadow-xs)]";
const PILL_IDLE_CLS = "border-transparent text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]";
const SECTION_HEAD_CLS =
  "inline-flex min-w-0 items-center gap-1.5 text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-muted)]";
const PARKED_ROW_CLS =
  "flex w-full items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] px-2 py-1.5 text-left text-caption transition-colors hover:bg-[var(--eh-hover)]";
const GOAL_DOT_CLS = "h-2 w-2 shrink-0 rounded-[2px]";
// The header band sits on the stage ground, apart from the pane-rail queue below it; its rows part on a soft hairline.
const BAR_CLS = "flex items-center justify-between bg-[var(--eh-bg)]";
const PROG_FILL_CLS = "h-full rounded-full bg-[var(--eh-text)] transition-[width] duration-200";

/** Redesigned Needs you Split-Queue with Project Focus Mode, Focus Sweep, 4 Decision Gates, and 3 Risk Tiers. */
export function NeedsYouPage({ agentId, onOpenExternal }: NeedsYouPageProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();

  const connectionMode = useWorkspace((s) => s.connectionMode);
  // In an agent's Space it is the agent that waits, not your assistant.
  const emberName = useWorkspace(
    (s) => (agentId && s.state?.agents?.find((a) => a.id === agentId)?.name) || s.state?.emberName?.name?.trim() || "Ember",
  );
  const browser = useWorkspace((s) => s.state?.browser ?? null);
  const storeWorking = useWorkspace((s) => s.state?.working ?? EMPTY_WORKING);
  const storeIssues = useWorkspace((s) => s.state?.issues ?? EMPTY_ISSUES);
  const storeProjects = useWorkspace((s) => s.state?.projects ?? EMPTY_PROJECTS);
  const storeRooms = useWorkspace((s) => s.state?.rooms ?? EMPTY_ROOMS);
  const agents = useWorkspace((s) => s.state?.agents);
  const taskThreads = useWorkspace((s) => s.state?.taskThreads);
  const storeApprovals = useWorkspace((s) => s.state?.approvals ?? EMPTY_APPROVALS);
  const connectionsCache = useWorkspace((s) => s.connectionsCache);
  const connectionsVersion = useWorkspace((s) => s.connectionsVersion);
  const spaces = useWorkspace((s) => s.spaces);

  const isPreview = connectionMode === "preview";

  const [fetchedApprovals, setFetchedApprovals] = useState<Approval[] | null>(null);
  const [fetchedConnections, setFetchedConnections] = useState<ConnectionView[] | null>(null);
  const [reconnectingIds, setReconnectingIds] = useState<Set<string>>(() => new Set());
  const [projectFilter, setProjectFilter] = useState<string>("all");
  const [focusedProjectKey, setFocusedProjectKey] = useState<string | null>(null);
  const [weightFilter, setWeightFilter] = useState<DecisionWeightFilter>("all");
  const [selectedItemId, setSelectedItemId] = useState<string | null>(null);
  const [laterOpen, setLaterOpen] = useState(false);
  const [parkedSwitcherOpen, setParkedSwitcherOpen] = useState(false);
  const [focusSweepOpen, setFocusSweepOpen] = useState(false);
  const [focusSweepIdx, setFocusSweepIdx] = useState(0);

  const [resolvedIds, setResolvedIds] = useState<Set<string>>(() => new Set());
  const [deferredIds, setDeferredIds] = useState<Set<string>>(() => new Set());
  const [submittingIds, setSubmittingIds] = useState<Set<string>>(() => new Set());
  const [sessionDecisionsByProject, setSessionDecisionsByProject] = useState<Record<string, SessionHandledDecision[]>>({});
  const [selectedChoiceByItem, setSelectedChoiceByItem] = useState<Record<string, number>>({});
  const [postedXByArtifact, setPostedXByArtifact] = useState<Record<number, number>>({});
  const [holdNotice, setHoldNotice] = useState<string | null>(null);
  // The calm cards can open onto the full queue (Later, Focus, filters) when you want it.
  const [fullQueue, setFullQueue] = useState(false);

  const parkedPopoverRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!client) return undefined;
    const ctrl = new AbortController();
    client
      .listApprovals({ state: "pending" }, ctrl.signal)
      .then((list) => {
        if (!ctrl.signal.aborted) setFetchedApprovals(list);
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [client]);

  useEffect(() => {
    if (!client || isPreview) return undefined;
    const ctrl = new AbortController();
    client
      .listConnections(undefined, ctrl.signal)
      .then((page) => {
        if (!ctrl.signal.aborted && Array.isArray(page?.connections)) {
          setFetchedConnections(page.connections);
        }
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [client, connectionsVersion, isPreview]);

  const connectionsSource = useMemo(() => fetchedConnections ?? connectionsCache, [connectionsCache, fetchedConnections]);

  useEffect(() => {
    if (!parkedSwitcherOpen) return undefined;
    const onPointerDown = (e: MouseEvent) => {
      if (parkedPopoverRef.current && !parkedPopoverRef.current.contains(e.target as Node)) {
        setParkedSwitcherOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    return () => window.removeEventListener("mousedown", onPointerDown);
  }, [parkedSwitcherOpen]);

  const workingRows = useMemo(() => {
    const raw = isPreview && storeWorking.length === 0 ? PREVIEW_NEEDS_WORK : storeWorking;
    if (raw.length > 0) {
      return raw.filter((row) => row.kind === "task" && (row.state === "needs_you" || Boolean(row.need)));
    }
    const issuesSource = isPreview && storeIssues.length <= 2 ? PREVIEW_ISSUES : storeIssues;
    return issuesSource
      .filter((iss) => iss.status === "waiting" && (iss.decision || iss.action))
      .map<WorkRow>((iss) => ({
        id: `issue-${iss.id}`,
        kind: "task",
        task: iss.id,
        title: iss.title,
        pid: iss.pid ?? null,
        area: iss.area ?? null,
        who: iss.owner,
        state: "needs_you",
        action: iss.action ?? iss.decision?.question ?? null,
        ask: iss.decision?.question ?? iss.action ?? null,
        options: iss.decision?.options ?? null,
        draft: typeof iss.decision?.draft === "string",
        need: iss.decision?.kind ?? "choose",
        asked: iss.decision?.asked ?? iss.updated,
        decideBy: iss.decideBy ?? iss.due ?? null,
        hardBy: iss.hardDeadline ?? iss.hard ?? undefined,
      }));
  }, [isPreview, storeIssues, storeWorking]);

  const issuesSource = useMemo(() => {
    if (!isPreview) return storeIssues;
    return [...PREVIEW_ISSUES, ...storeIssues];
  }, [isPreview, storeIssues]);

  const approvalsSource = useMemo(() => {
    const all = fetchedApprovals ?? (storeApprovals.length > 0 ? storeApprovals : isPreview ? PREVIEW_APPROVALS : []);
    return agentId ? all.filter((a) => a.agent === agentId) : all;
  }, [agentId, fetchedApprovals, isPreview, storeApprovals]);

  const approvalsSummary = useMemo(() => {
    const pending = approvalsSource.filter((a) => a.state === "pending" && !resolvedIds.has(`approval-${a.id}`));
    const yours = pending.filter((a) => a.waitsOnOwner !== false);
    return { total: pending.length, yours: yours.length, others: pending.length - yours.length };
  }, [approvalsSource, resolvedIds]);

  const today = todayIsoDay();
  const allItems = useMemo(
    () =>
      buildNeedsItems({
        workingRows: agentId
          ? workingRows.filter((w) => {
              const issue = issuesSource.find((i) => i.id === w.task);
              const task = { id: w.task ?? 0, pid: w.pid ?? issue?.pid, threadRoom: issue?.threadRoom };
              return roomAgent(agentTaskRoomId(task, storeRooms, taskThreads), storeRooms, agents)?.id === agentId;
            })
          : workingRows,
        issues: issuesSource,
        approvals: approvalsSource,
        projects: storeProjects,
        connections: connectionsSource,
        deferredIds,
        resolvedIds,
        previewDecisions: isPreview ? PREVIEW_DECISIONS_BY_TASK : undefined,
        today,
      }),
    [
      agentId,
      agents,
      approvalsSource,
      connectionsSource,
      deferredIds,
      isPreview,
      issuesSource,
      resolvedIds,
      storeProjects,
      storeRooms,
      taskThreads,
      today,
      workingRows,
    ],
  );

  // Active-only Project Filter Pills (update live as items resolve)
  const activeProjectPills = useMemo(() => groupActiveProjects(allItems, weightFilter), [allItems, weightFilter]);
  const totalActiveInWeight = useMemo(() => activeProjectPills.reduce((sum, p) => sum + p.items.length, 0), [activeProjectPills]);

  // Split-queue sections based on active filter / Project Focus Mode
  const splitSections = useMemo(
    () =>
      buildSplitQueueSections(allItems, {
        projectFilter,
        focusedProjectKey,
        weightFilter,
      }),
    [allItems, focusedProjectKey, projectFilter, weightFilter],
  );

  const urgentCount = useMemo(() => allItems.filter((it) => it.horizon === "blocking" || it.horizon === "today").length, [allItems]);
  const totalActiveCount = useMemo(() => allItems.filter((it) => it.horizon !== "later").length, [allItems]);
  const totalLaterCount = useMemo(() => allItems.filter((it) => it.horizon === "later").length, [allItems]);

  const isFocused = focusedProjectKey !== null;
  const activeSingleProjectKey = focusedProjectKey ?? (projectFilter !== "all" ? projectFilter : null);
  const singleProjectCleared = activeSingleProjectKey !== null && isProjectCleared(allItems, activeSingleProjectKey);

  const focusedProjectMeta = useMemo(() => {
    if (!activeSingleProjectKey) return null;
    if (activeSingleProjectKey === "none") return { name: "Other", goalId: null as number | null };
    const pid = Number.parseInt(activeSingleProjectKey, 10);
    const known = storeProjects.find((p) => p.id === pid);
    if (known) return { name: known.name, goalId: known.goal ?? null };
    const sample = allItems.find((i) => i.projectKey === activeSingleProjectKey);
    return { name: sample?.projectName ?? "Project", goalId: sample?.goalId ?? null };
  }, [activeSingleProjectKey, allItems, storeProjects]);

  const parkedSummary = useMemo(
    () => (focusedProjectKey ? buildParkedProjectsSummary(allItems, focusedProjectKey) : { projectCount: 0, itemCount: 0, projects: [] }),
    [allItems, focusedProjectKey],
  );
  const nextProject = useMemo(
    () => (focusedProjectKey ? getNextOpenProject(allItems, focusedProjectKey) : null),
    [allItems, focusedProjectKey],
  );

  // Keep selectedItemId valid across filter/resolve transitions
  const effectiveSelectedItem = useMemo<NeedsItem | null>(() => {
    if (singleProjectCleared) return null;
    const pool = [...splitSections.orderedActiveItems, ...splitSections.laterItems];
    if (selectedItemId) {
      const found = pool.find((it) => it.id === selectedItemId);
      if (found) return found;
    }
    return splitSections.orderedActiveItems[0] ?? splitSections.laterItems[0] ?? null;
  }, [selectedItemId, singleProjectCleared, splitSections.laterItems, splitSections.orderedActiveItems]);

  const selectedActiveIndex = effectiveSelectedItem
    ? splitSections.orderedActiveItems.findIndex((it) => it.id === effectiveSelectedItem.id)
    : -1;

  // Focus Sweep pool
  const sweepPool = useMemo(() => {
    if (focusedProjectKey) {
      return splitSections.orderedActiveItems;
    }
    const urgent = splitSections.orderedActiveItems.filter((it) => it.horizon === "blocking" || it.horizon === "today");
    return urgent.length > 0 ? urgent : splitSections.orderedActiveItems;
  }, [focusedProjectKey, splitSections.orderedActiveItems]);

  const clampedSweepIdx = sweepPool.length === 0 ? 0 : Math.min(focusSweepIdx, sweepPool.length - 1);
  const activeSweepItem = sweepPool[clampedSweepIdx] ?? null;

  const advanceSelectionAfter = useCallback(
    (handledId: string) => {
      const remaining = splitSections.orderedActiveItems.filter((it) => it.id !== handledId);
      setSelectedItemId(remaining[0]?.id ?? null);
      if (focusSweepOpen) {
        setFocusSweepIdx((prev) => Math.max(0, Math.min(prev, Math.max(0, remaining.length - 1))));
      }
    },
    [focusSweepOpen, splitSections.orderedActiveItems],
  );

  const recordHandledDecision = useCallback((item: NeedsItem, outcomeLabel: string) => {
    setSessionDecisionsByProject((prev) => {
      const existing = prev[item.projectKey] ?? [];
      if (existing.some((d) => d.id === item.id)) return prev;
      return {
        ...prev,
        [item.projectKey]: [...existing, { id: item.id, key: item.key, title: item.title, outcomeLabel, gate: item.gate }],
      };
    });
  }, []);

  const removeSessionDecision = useCallback((projectKey: string, id: string) => {
    setSessionDecisionsByProject((prev) => ({
      ...prev,
      [projectKey]: (prev[projectKey] ?? []).filter((d) => d.id !== id),
    }));
  }, []);

  const enterProjectFocus = useCallback((projectKey: string) => {
    setFocusedProjectKey(projectKey);
    setProjectFilter(projectKey);
    setParkedSwitcherOpen(false);
    setHoldNotice(null);
    setFocusSweepIdx(0);
    setSelectedItemId(null);
  }, []);

  const exitProjectFocus = useCallback(() => {
    setFocusedProjectKey(null);
    setProjectFilter("all");
    setParkedSwitcherOpen(false);
    setFocusSweepOpen(false);
    setHoldNotice(null);
    setSelectedItemId(null);
  }, []);

  const startResolution = useCallback(
    (item: NeedsItem, outcome: string) => {
      setHoldNotice(null);
      mutateSet(setSubmittingIds, item.id, true);
      mutateSet(setResolvedIds, item.id, true);
      recordHandledDecision(item, outcome);
      advanceSelectionAfter(item.id);
    },
    [advanceSelectionAfter, recordHandledDecision],
  );

  const rollbackResolution = useCallback(
    (item: NeedsItem, title: string, err: unknown, fallback: string) => {
      mutateSet(setResolvedIds, item.id, false);
      removeSessionDecision(item.projectKey, item.id);
      setSelectedItemId(item.id);
      pushToast({
        tone: "danger",
        title,
        description: err instanceof Error ? err.message : fallback,
      });
    },
    [pushToast, removeSessionDecision],
  );

  const handleResolveTask = useCallback(
    async (item: NeedsItem, choice: string) => {
      const taskId = item.taskId;
      if (!taskId) return;

      const outcomeLabel =
        item.gate === "approve" && (choice.includes("\n") || choice.length > 40)
          ? "Sent approved draft"
          : choice.length > 42
            ? `${choice.slice(0, 39)}…`
            : choice;
      startResolution(item, outcomeLabel);

      try {
        if (client) {
          await client.applySettings({ taskDecide: taskId, choice });
          await store.getState().refreshRoomState();
        }
        pushToast({
          tone: "success",
          title: "Decision submitted",
          description: `${item.title}: "${choice.slice(0, 72)}${choice.length > 72 ? "…" : ""}"`,
          action: isPreview
            ? {
                label: "Undo",
                onClick: () => {
                  mutateSet(setResolvedIds, item.id, false);
                  removeSessionDecision(item.projectKey, item.id);
                  setSelectedItemId(item.id);
                },
              }
            : undefined,
        });
      } catch (err: unknown) {
        rollbackResolution(item, "Could not submit decision", err, "Server refused the decision.");
      } finally {
        mutateSet(setSubmittingIds, item.id, false);
      }
    },
    [client, isPreview, pushToast, removeSessionDecision, rollbackResolution, startResolution, store],
  );

  const handleDecideApproval = useCallback(
    async (item: NeedsItem, decision: "approve" | "reject", reason?: string) => {
      const appr = item.approval;
      if (!appr) return;

      const outcome = decision === "approve" ? (item.tier === 3 ? "Authorized via 1.2s hold" : "Approved") : "Rejected";
      startResolution(item, outcome);

      try {
        if (client) {
          await client.decideApproval(appr.id, decision, appr.payloadHash, reason);
          await store.getState().refreshRoomState();
        }
        pushToast({
          tone: decision === "approve" ? "success" : "info",
          title: decision === "approve" ? "Approval granted" : "Approval rejected",
          description: appr.summary,
        });
      } catch (err: unknown) {
        rollbackResolution(item, "Approval failed", err, "Could not record approval decision.");
      } finally {
        mutateSet(setSubmittingIds, item.id, false);
      }
    },
    [client, pushToast, rollbackResolution, startResolution, store],
  );

  const handleDeferLater = useCallback(
    async (item: NeedsItem) => {
      setHoldNotice(null);
      mutateSet(setDeferredIds, item.id, true);
      advanceSelectionAfter(item.id);

      const parkUntil = new Date(Date.now() + 31 * 86_400_000).toISOString();
      try {
        if (client && item.taskId) {
          await client.applySettings({ todoPark: item.taskId, until: parkUntil });
          await store.getState().refreshRoomState();
        }
        pushToast({
          tone: "info",
          title: "Moved to Later",
          description: `${item.key} · ${item.title}`,
          durationMs: 7000,
          action: {
            label: "Undo",
            onClick: () => {
              mutateSet(setDeferredIds, item.id, false);
              setSelectedItemId(item.id);
              if (client && item.taskId) {
                fireAndForget(client.applySettings({ todoPark: item.taskId, until: null }).then(() => store.getState().refreshRoomState()));
              }
            },
          },
        });
      } catch (err: unknown) {
        mutateSet(setDeferredIds, item.id, false);
        setSelectedItemId(item.id);
        pushToast({
          tone: "danger",
          title: "Could not move to Later",
          description: err instanceof Error ? err.message : "Server refused update.",
        });
      }
    },
    [advanceSelectionAfter, client, pushToast, store],
  );

  const handleSkipItem = useCallback(
    (item: NeedsItem) => {
      setHoldNotice(null);
      if (focusSweepOpen) {
        if (sweepPool.length > 1) {
          setFocusSweepIdx((prev) => (prev + 1) % sweepPool.length);
        }
        return;
      }
      const list = splitSections.orderedActiveItems;
      if (list.length > 1) {
        const idx = list.findIndex((it) => it.id === item.id);
        const nextItem = list[(idx + 1) % list.length];
        if (nextItem) setSelectedItemId(nextItem.id);
      }
      pushToast({
        tone: "info",
        title: "Skipped for now",
        description: `${item.key} · ${item.title}`,
        durationMs: 4500,
        action: {
          label: "Undo",
          onClick: () => setSelectedItemId(item.id),
        },
      });
    },
    [focusSweepOpen, pushToast, splitSections.orderedActiveItems, sweepPool.length],
  );

  const handleReconnectConnection = useCallback(
    async (item: NeedsItem) => {
      const conn = item.connectionView;
      const connId = item.connectionAlert?.connection ?? conn?.id;
      if (!connId) return;
      if (!client) {
        store.getState().navigate({ kind: "connections" });
        return;
      }
      mutateSet(setReconnectingIds, connId, true);
      try {
        const flow = await client.reauthConnection(connId);
        onOpenExternal(flow.authorizeUrl);
        pushToast({
          tone: "info",
          title: `Sign in opened for ${conn?.label ?? connId}`,
          description: "Paused work resumes automatically once signed in.",
        });
      } catch (err: unknown) {
        pushToast({
          tone: "danger",
          title: "Could not start sign-in",
          description: err instanceof Error ? err.message : "Open Connections to reconnect.",
        });
        store.getState().navigate({ kind: "connections" });
      } finally {
        mutateSet(setReconnectingIds, connId, false);
      }
    },
    [client, onOpenExternal, pushToast, store],
  );

  const handleSnoozeConnection = useCallback(
    async (item: NeedsItem) => {
      const conn = item.connectionView;
      const connId = item.connectionAlert?.connection ?? conn?.id;
      if (!connId) return;
      mutateSet(setDeferredIds, item.id, true);
      advanceSelectionAfter(item.id);
      try {
        if (client) {
          await client.patchConnection(connId, { snoozedUntil: new Date(Date.now() + 86_400_000).toISOString() });
          await store.getState().refreshConnections();
          await store.getState().refreshRoomState();
        }
        pushToast({
          tone: "info",
          title: `Snoozed ${conn?.label ?? connId} for 24 hours`,
        });
      } catch (err: unknown) {
        mutateSet(setDeferredIds, item.id, false);
        setSelectedItemId(item.id);
        pushToast({
          tone: "danger",
          title: "Could not snooze connection",
          description: err instanceof Error ? err.message : "Server refused update.",
        });
      }
    },
    [advanceSelectionAfter, client, pushToast, store],
  );

  const handleRequestTweak = useCallback(
    async (item: NeedsItem, note: string) => {
      if (client && item.taskId) {
        const s = store.getState().state;
        const threadRoomId = resolveTaskThreadRoomId(s, item.taskId);
        const parentRoomId = resolveTaskHostRoomId(s, item.taskId, 1);
        await sendToThread(client, { threadRoomId, parentRoomId, taskId: item.taskId, isWorking: false }, { text: note, files: [] });
        await store.getState().refreshRoomState();
      }
      pushToast({
        tone: "info",
        title: `Revision sent to ${emberName}`,
        description: note,
      });
    },
    [client, emberName, pushToast, store],
  );

  const handleMarkXPosted = useCallback(
    async (artifactId: number, optionIndex: number) => {
      if (client) {
        await client.applySettings({ xPosted: artifactId, option: optionIndex });
        await store.getState().refreshRoomState();
        return;
      }
      setPostedXByArtifact((prev) => ({ ...prev, [artifactId]: optionIndex }));
    },
    [client, store],
  );

  // Scoped keyboard shortcuts: F (Focus Sweep), ↑/↓ (queue nav), ←/→ (sweep nav), A (Approve/Confirm — blocked on Tier 3), L (Later), S (Skip), Esc
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT" || target.isContentEditable)
      ) {
        return;
      }
      if (typeof document !== "undefined" && document.querySelector('[role="dialog"]')) {
        return;
      }

      const lower = e.key.toLowerCase();
      if (lower === "f") {
        e.preventDefault();
        setFocusSweepOpen((prev) => !prev);
        setFocusSweepIdx(0);
        setHoldNotice(null);
        return;
      }

      if (e.key === "Escape") {
        if (parkedSwitcherOpen) {
          e.preventDefault();
          setParkedSwitcherOpen(false);
        } else if (focusSweepOpen) {
          e.preventDefault();
          setFocusSweepOpen(false);
          setHoldNotice(null);
        } else if (focusedProjectKey) {
          e.preventDefault();
          exitProjectFocus();
        }
        return;
      }

      const currentItem = focusSweepOpen ? activeSweepItem : effectiveSelectedItem;

      if (focusSweepOpen) {
        if (e.key === "ArrowRight") {
          e.preventDefault();
          if (sweepPool.length > 0) setFocusSweepIdx((prev) => Math.min(sweepPool.length - 1, prev + 1));
          setHoldNotice(null);
          return;
        }
        if (e.key === "ArrowLeft") {
          e.preventDefault();
          setFocusSweepIdx((prev) => Math.max(0, prev - 1));
          setHoldNotice(null);
          return;
        }
      } else {
        if (e.key === "ArrowDown" && splitSections.orderedActiveItems.length > 0) {
          e.preventDefault();
          const curIdx = currentItem ? splitSections.orderedActiveItems.findIndex((i) => i.id === currentItem.id) : -1;
          const next = splitSections.orderedActiveItems[(curIdx + 1) % splitSections.orderedActiveItems.length];
          if (next) {
            setSelectedItemId(next.id);
            setHoldNotice(null);
          }
          return;
        }
        if (e.key === "ArrowUp" && splitSections.orderedActiveItems.length > 0) {
          e.preventDefault();
          const curIdx = currentItem ? splitSections.orderedActiveItems.findIndex((i) => i.id === currentItem.id) : 0;
          const prevIdx = (curIdx - 1 + splitSections.orderedActiveItems.length) % splitSections.orderedActiveItems.length;
          const next = splitSections.orderedActiveItems[prevIdx];
          if (next) {
            setSelectedItemId(next.id);
            setHoldNotice(null);
          }
          return;
        }
      }

      if (!currentItem || submittingIds.has(currentItem.id)) return;

      if (lower === "l") {
        e.preventDefault();
        fireAndForget(handleDeferLater(currentItem));
      } else if (lower === "s") {
        e.preventDefault();
        handleSkipItem(currentItem);
      } else if (lower === "a") {
        e.preventDefault();
        if (currentItem.tier === 3) {
          setHoldNotice("Blocked: Tier 3 high-stakes actions require holding for 1.2s — keyboard shortcut A is disabled.");
          return;
        }
        if (currentItem.approval) {
          fireAndForget(handleDecideApproval(currentItem, "approve"));
          return;
        }
        const dec = currentItem.decision;
        if (!dec) return;
        const selectedIdx =
          selectedChoiceByItem[currentItem.id] ?? (typeof dec.recommend === "number" && dec.recommend >= 0 ? dec.recommend : 0);
        const options = dec.options ?? [];
        const choiceValue =
          dec.draft && dec.draft.trim()
            ? dec.draft.trim()
            : (options[selectedIdx] ?? dec.choices?.[selectedIdx]?.title ?? options[0] ?? "Approve");
        fireAndForget(handleResolveTask(currentItem, choiceValue));
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    activeSweepItem,
    effectiveSelectedItem,
    exitProjectFocus,
    focusSweepOpen,
    focusedProjectKey,
    handleDecideApproval,
    handleDeferLater,
    handleResolveTask,
    handleSkipItem,
    parkedSwitcherOpen,
    selectedChoiceByItem,
    splitSections.orderedActiveItems,
    submittingIds,
    sweepPool.length,
  ]);

  const renderDecisionSurface = (item: NeedsItem, compactMode = false) => {
    const taskId = item.taskId ?? 0;
    const iss = item.issue;

    const baseDecision: Decision = item.decision ?? {
      question: item.approval
        ? `${item.approval.agentName ?? item.approval.agent} requests ${item.approval.kind} authorization`
        : item.title,
      kind: item.gate === "verify" ? "approve" : "approve",
      options: item.approval ? ["Approve", "Reject"] : ["Approve", "Hold"],
      asked: item.askedAt,
      context: item.whyNow,
    };

    const artifacts = iss?.artifacts?.map((art) => {
      const localChoice = postedXByArtifact[art.id];
      if (typeof localChoice === "number" && art.x && !art.x.posted) {
        return {
          ...art,
          x: {
            ...art.x,
            posted: { option: localChoice, text: (art.x.replies ?? [])[localChoice]?.text ?? "", at: new Date().toISOString() },
          },
        };
      }
      return art;
    });

    const selectedIdx =
      selectedChoiceByItem[item.id] ??
      (typeof baseDecision.recommend === "number" && baseDecision.recommend >= 0 ? baseDecision.recommend : 0);

    return (
      <DecisionCard
        key={item.id}
        taskId={taskId}
        cardTestId={item.approval ? `decision-card-approval-${item.approval.id}` : `decision-card-${taskId}`}
        taskKey={item.key}
        title={item.title}
        projectName={item.projectName}
        goalId={item.goalId}
        needKind={baseDecision.kind}
        decideBy={item.decideBy}
        hardBy={item.hardBy}
        asked={item.askedAt}
        decision={baseDecision}
        artifacts={artifacts}
        submitting={submittingIds.has(item.id)}
        compact={compactMode}
        gate={item.gate}
        riskTier={item.tier}
        tier3Reason={item.tier3Reason}
        isBlocking={item.horizon === "blocking"}
        agentName={emberName}
        agentRole={item.approval ? castRoleFor({ id: item.approval.agent, name: item.approval.agentName }) : "lead"}
        approval={item.approval}
        evidence={{
          body: iss?.body ?? null,
          history: iss && "history" in iss && Array.isArray(iss.history) ? iss.history : null,
          runs: iss && "runs" in iss && Array.isArray(iss.runs) ? iss.runs : null,
        }}
        browserHandoff={
          item.gate === "handoff" && !item.connectionAlert
            ? {
                url: browser?.url ?? null,
                control: browser?.control ?? null,
                onOpenBrowser: () => store.getState().navigate({ kind: "browser" }),
              }
            : null
        }
        connectionAuth={
          item.connectionAlert
            ? {
                connectionId: item.connectionAlert.connection,
                label: item.connectionView?.label ?? item.connectionAlert.connection,
                connector: item.connectionView?.connector ?? item.connectionAlert.connection,
                dependents: item.connectionView?.dependents,
                reconnecting: reconnectingIds.has(item.connectionAlert.connection),
                onReconnect: () => handleReconnectConnection(item),
                onSnooze: () => handleSnoozeConnection(item),
                onOpenConnections: () => store.getState().navigate({ kind: "connections" }),
              }
            : null
        }
        matchedConnection={
          item.approval
            ? (() => {
                const matched = matchConnectionForApproval(item.approval, connectionsSource);
                if (!matched) {
                  return isFixedCoreAction(item.approval.kind)
                    ? { id: "", label: "Fixed-core", connector: "", spaceNames: [], fixedCore: true }
                    : null;
                }
                const spaceNames = matched.allSpaces
                  ? ["All spaces"]
                  : matched.spaces.map((id) => spaces.find((sp) => sp.id === id)?.name).filter((n): n is string => Boolean(n));
                return {
                  id: matched.id,
                  label: matched.label,
                  connector: matched.connector,
                  spaceNames,
                  fixedCore: isFixedCoreAction(item.approval.kind),
                };
              })()
            : null
        }
        selectedChoiceIndex={selectedIdx}
        onSelectedChoiceIndexChange={(idx) => setSelectedChoiceByItem((prev) => ({ ...prev, [item.id]: idx }))}
        onOpenTask={taskId > 0 ? () => openThreadInPane(store, { kind: "task", taskId }) : undefined}
        onOpenApprovals={
          item.approval ? () => store.getState().navigate({ kind: "approval", approvalId: item.approval!.id, agentId }) : undefined
        }
        onOpenExternal={onOpenExternal}
        onOpenFile={(file) => store.getState().openFileViewer({ name: file.name, url: file.url, kind: "file", path: file.url }, "modal")}
        onSubmitChoice={(choice) => handleResolveTask(item, choice)}
        onApproveApproval={item.approval ? (reason) => handleDecideApproval(item, "approve", reason) : undefined}
        onRejectApproval={item.approval ? (reason) => handleDecideApproval(item, "reject", reason) : undefined}
        onRequestTweak={(note) => handleRequestTweak(item, note)}
        onDeferLater={() => fireAndForget(handleDeferLater(item))}
        onSkip={() => handleSkipItem(item)}
        onMarkXPosted={handleMarkXPosted}
        holdNotice={holdNotice}
        onHoldEarlyRelease={(heldMs) => {
          const secs = (heldMs / 1000).toFixed(1);
          setHoldNotice(`Held ${secs}s — hold for 1.2s to confirm. Single clicks are blocked on Tier 3 actions.`);
        }}
      />
    );
  };

  const renderQueueRow = (item: NeedsItem) => {
    const selected = effectiveSelectedItem?.id === item.id;
    const gate = gateMetadata(item.gate);
    return (
      <button
        key={item.id}
        type="button"
        data-testid={`queue-item-${item.id}`}
        onClick={() => {
          setSelectedItemId(item.id);
          setHoldNotice(null);
        }}
        aria-current={selected ? "true" : undefined}
        className={cn(
          "relative flex w-full shrink-0 flex-col gap-1 rounded-[var(--eh-radius-row)] border border-transparent px-2.5 py-2 text-left transition-[background-color,border-color,box-shadow] duration-100",
          "focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]",
          selected ? "eh-selected" : "hover:bg-[var(--eh-hover)]",
        )}
      >
        <div className="flex items-center justify-between gap-1.5">
          <div className="flex min-w-0 items-center gap-1.5 text-micro text-[var(--eh-text-faint)]">
            <span
              aria-hidden="true"
              style={{ backgroundColor: horizonDotColor(item.horizon) }}
              className="h-1.5 w-1.5 shrink-0 rounded-full"
            />
            <span className="shrink-0 font-mono">{item.key}</span>
            <span aria-hidden="true">·</span>
            <span className="truncate">{item.projectName}</span>
          </div>
          <div className="flex shrink-0 items-center gap-1">
            {item.tier === 3 && (
              <Badge tone="danger" className="px-1.5 py-0 text-micro">
                Tier 3
              </Badge>
            )}
            <Badge tone={gate.tone} className="px-1.5 py-0 text-micro">
              {gate.short}
            </Badge>
          </div>
        </div>

        <div
          className={cn(
            "line-clamp-2 text-caption leading-snug",
            selected ? "font-semibold text-[var(--eh-text)]" : "font-medium text-[var(--eh-text-muted)]",
          )}
        >
          {item.title}
        </div>

        <div className="flex items-center gap-1.5 truncate text-micro text-[var(--eh-text-muted)]">
          {item.askedAt && (
            <>
              <span className="shrink-0 text-[var(--eh-text-faint)]">{formatRelativeTime(item.askedAt)}</span>
              <span aria-hidden="true">·</span>
            </>
          )}
          <span className="truncate">{item.pickHint}</span>
        </div>
      </button>
    );
  };

  const focusedHandledDecisions = activeSingleProjectKey ? (sessionDecisionsByProject[activeSingleProjectKey] ?? []) : [];
  const focusedTotalInitial = activeSingleProjectKey ? splitSections.orderedActiveItems.length + focusedHandledDecisions.length : 0;
  const focusedDoneCount = focusedHandledDecisions.length;
  const focusedPct = focusedTotalInitial > 0 ? Math.round((focusedDoneCount / focusedTotalInitial) * 100) : 100;
  const focusedLaterCount = activeSingleProjectKey
    ? allItems.filter((it) => it.horizon === "later" && it.projectKey === activeSingleProjectKey).length
    : 0;
  const isCompletelyEmpty = allItems.length === 0 && !isFocused;
  const showProjectPillsBar =
    (!isCompletelyEmpty && (activeProjectPills.length > 1 || projectFilter !== "all" || isFocused)) || approvalsSummary.total > 0;
  const showLeftQueueAside =
    Boolean(activeSingleProjectKey) || splitSections.orderedActiveItems.length > 0 || splitSections.laterItems.length > 0;

  // A handful of asks, none parked or broken: answer them as calm cards instead of the full queue.
  const leadRoomId = useMemo(() => listSidebarRooms(storeRooms, agents).mainRoom?.id ?? null, [agents, storeRooms]);
  const waitingCards = useMemo(() => {
    // An agent's own Space keeps its scoped queue; the cards are the whole "Waiting for your yes".
    if (agentId || fullQueue || isFocused || focusSweepOpen || projectFilter !== "all" || weightFilter !== "all") return null;
    const active = allItems.filter((it) => it.horizon !== "later");
    if (!fitsEditorial(active, totalLaterCount)) return null;
    return buildWaitingCards(active, { agents: agents ?? [], leadName: emberName, leadRoomId });
  }, [
    agentId,
    agents,
    allItems,
    emberName,
    focusSweepOpen,
    fullQueue,
    isFocused,
    leadRoomId,
    projectFilter,
    totalLaterCount,
    weightFilter,
  ]);

  const openAsker = useCallback(
    (asker: WaitingAsker, item: NeedsItem) => {
      if (item.taskId)
        openThreadInPane(store, { kind: "task", taskId: item.taskId, ...(asker.roomId != null ? { roomId: asker.roomId } : {}) });
      else if (asker.roomId != null) store.getState().navigate({ kind: "room", roomId: asker.roomId });
    },
    [store],
  );

  const closeSweep = useCallback(() => {
    setFocusSweepOpen(false);
    setHoldNotice(null);
  }, []);

  const moveSweep = useCallback(
    (delta: number) => {
      setFocusSweepIdx((p) => Math.max(0, Math.min(Math.max(0, sweepPool.length - 1), p + delta)));
      setHoldNotice(null);
    },
    [sweepPool.length],
  );

  const renderFocusHeaderBtn = (projectKey: string, mutedStyle = false) => (
    <button
      type="button"
      data-testid={`focus-project-header-${projectKey}`}
      onClick={() => enterProjectFocus(projectKey)}
      className={cn(
        "inline-flex h-5 shrink-0 items-center gap-1 rounded-full border px-2 text-micro font-medium transition-colors hover:border-[var(--eh-text)]/40 hover:bg-[var(--eh-selected-bg)] hover:text-[var(--eh-text)]",
        mutedStyle
          ? "border-transparent px-1.5 text-[var(--eh-text-faint)] opacity-75 group-hover/proj:border-[var(--eh-border-subtle)] group-hover/proj:bg-[var(--eh-bg)] group-hover/proj:opacity-100"
          : "border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] text-[var(--eh-text-muted)]",
      )}
    >
      <Icon name="target" className="h-2.5 w-2.5" aria-hidden="true" />
      <span>Focus</span>
    </button>
  );

  const renderClosure = () =>
    focusedProjectMeta ? (
      <ProjectClosureCard
        projectName={focusedProjectMeta.name}
        goalId={focusedProjectMeta.goalId}
        agentName={emberName}
        decisions={focusedHandledDecisions}
        laterCount={focusedLaterCount}
        parked={parkedSummary}
        nextProject={nextProject}
        onContinueNext={enterProjectFocus}
        onDoneForNow={exitProjectFocus}
      />
    ) : null;

  if (waitingCards) {
    return (
      <div
        data-testid="needs-you-page"
        data-layout="cards"
        className="relative flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]"
      >
        <WaitingForYes
          cards={waitingCards}
          submitting={submittingIds}
          onChoose={(item, choice) => fireAndForget(handleResolveTask(item, choice))}
          onApproval={(item, decision) => fireAndForget(handleDecideApproval(item, decision))}
          onOpenAsker={openAsker}
          onShowQueue={() => setFullQueue(true)}
        />
      </div>
    );
  }

  return (
    <div data-testid="needs-you-page" className="relative flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      {/* Unified Header Toolbar */}
      <div
        data-testid="needs-you-header"
        className={cn(
          BAR_CLS,
          "flex-wrap gap-2 pr-4",
          showProjectPillsBar ? "border-b border-[var(--eh-border-subtle)]" : "border-b border-[var(--eh-border)]",
        )}
      >
        <div
          className={cn(
            "flex min-w-0 items-center justify-between gap-3 px-4 py-2.5",
            showLeftQueueAside && "border-r border-[var(--eh-border-subtle)] md:w-[344px] md:shrink-0",
          )}
        >
          <div className="flex items-center gap-2">
            <h1 className="text-body font-bold tracking-[-0.02em] text-[var(--eh-text)]">Needs you</h1>
            {isCompletelyEmpty ? (
              <Badge tone="success" dot data-testid="header-urgent-count">
                All clear
              </Badge>
            ) : isFocused ? (
              <Badge tone="accent" data-testid="header-urgent-count">
                {splitSections.orderedActiveItems.length} in focus
              </Badge>
            ) : (
              <Badge
                tone={urgentCount > 0 ? "focal" : "neutral"}
                variant={urgentCount > 0 ? "solid" : "soft"}
                data-testid="header-urgent-count"
              >
                {urgentCount} urgent
              </Badge>
            )}
          </div>
          {!isCompletelyEmpty && (
            <span className="text-micro text-[var(--eh-text-faint)] tabular-nums">
              {isFocused
                ? focusedProjectMeta?.name
                : totalLaterCount > 0
                  ? `${totalActiveCount} active · ${totalLaterCount} later`
                  : `${totalActiveCount} active`}
            </span>
          )}
        </div>

        {!isCompletelyEmpty && (
          <div className="flex min-w-0 flex-1 flex-wrap items-center justify-between gap-2 px-4 py-2">
            <span className="text-caption text-[var(--eh-text-faint)] tabular-nums">
              {selectedActiveIndex >= 0
                ? `${selectedActiveIndex + 1} of ${splitSections.orderedActiveItems.length} ${isFocused ? "in focus" : "active"}`
                : singleProjectCleared && focusedProjectMeta
                  ? `${focusedProjectMeta.name} clear`
                  : `${splitSections.orderedActiveItems.length} active`}
            </span>

            <div className="flex flex-wrap items-center gap-2">
              <SegmentedControl
                size="sm"
                aria-label="Filter by decision weight"
                value={weightFilter}
                onChange={(next) => {
                  setWeightFilter(next);
                  setSelectedItemId(null);
                }}
                options={[
                  { value: "all", label: "All" },
                  { value: "quick", label: "Quick approvals" },
                  { value: "choices", label: "Choices" },
                  { value: "only-you", label: "Only you" },
                ]}
              />

              <Button
                size="sm"
                variant="secondary"
                shortcut="F"
                data-testid="focus-sweep-btn"
                iconLeft={<Icon name="target" className="h-3.5 w-3.5" aria-hidden="true" />}
                onClick={() => {
                  setFocusSweepIdx(0);
                  setFocusSweepOpen(true);
                  setHoldNotice(null);
                }}
              >
                {isFocused && focusedProjectMeta ? `Sweep ${focusedProjectMeta.name}` : "Focus Sweep"}
              </Button>
            </div>
          </div>
        )}
      </div>

      {/* Active-Only Project Filter Pills Bar + Compact Approvals Banner Trigger */}
      {showProjectPillsBar && (
        <div
          data-testid="needs-you-filter-bar"
          className={cn(BAR_CLS, "min-h-[40px] flex-wrap gap-2 border-b border-[var(--eh-border)] px-4 py-1.5")}
        >
          <div className="flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto" role="group" aria-label="Filter by project">
            <button
              type="button"
              data-testid="project-pill-all"
              aria-pressed={!isFocused && projectFilter === "all"}
              onClick={() => {
                setFocusedProjectKey(null);
                setProjectFilter("all");
                setSelectedItemId(null);
              }}
              className={cn(
                PILL_BASE_CLS,
                "shrink-0 rounded-full",
                !isFocused && projectFilter === "all" ? PILL_ACTIVE_CLS : PILL_IDLE_CLS,
                isFocused && "opacity-55",
              )}
            >
              <span>All</span>
              {!isFocused && <span className="text-micro text-[var(--eh-text-faint)] tabular-nums">{totalActiveInWeight}</span>}
            </button>

            {activeProjectPills.map((proj) => {
              const focusedPill = focusedProjectKey === proj.projectKey;
              const filteredPill = !isFocused && projectFilter === proj.projectKey;
              const mutedPill = isFocused && !focusedPill;
              return (
                <div key={proj.projectKey} className="inline-flex shrink-0 items-center">
                  <button
                    type="button"
                    data-testid={`project-pill-${proj.projectKey}`}
                    aria-pressed={focusedPill || filteredPill}
                    onClick={() => {
                      if (isFocused) {
                        enterProjectFocus(proj.projectKey);
                      } else {
                        setProjectFilter(proj.projectKey);
                        setSelectedItemId(null);
                      }
                    }}
                    className={cn(
                      PILL_BASE_CLS,
                      filteredPill ? "rounded-l-full" : "rounded-full",
                      focusedPill
                        ? "border-[var(--eh-border-heavy)] bg-[var(--eh-selected-bg)] font-semibold text-[var(--eh-text)]"
                        : filteredPill
                          ? PILL_ACTIVE_CLS
                          : PILL_IDLE_CLS,
                      mutedPill && "opacity-55 hover:opacity-90",
                    )}
                  >
                    <span aria-hidden="true" style={{ backgroundColor: goalDotVar(proj.goalId) }} className="h-1.5 w-1.5 rounded-[2px]" />
                    <span>{proj.name}</span>
                    {!mutedPill && <span className="text-micro text-[var(--eh-text-faint)] tabular-nums">{proj.items.length}</span>}
                  </button>
                  {filteredPill && (
                    <button
                      type="button"
                      data-testid={`focus-project-pill-${proj.projectKey}`}
                      aria-label={`Focus ${proj.name}`}
                      title={`Lock into Project Focus Mode for ${proj.name}`}
                      onClick={() => enterProjectFocus(proj.projectKey)}
                      className="inline-flex h-6.5 w-6 items-center justify-center rounded-r-full border border-l-0 border-[var(--eh-border-heavy)] bg-[var(--eh-selected-bg)] text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-selected-bg)] hover:text-[var(--eh-text)]"
                    >
                      <Icon name="target" className="h-3 w-3" aria-hidden="true" />
                    </button>
                  )}
                </div>
              );
            })}
          </div>

          <div className="flex shrink-0 items-center gap-2">
            {!isFocused && projectFilter !== "all" && focusedProjectMeta && (
              <Button
                size="sm"
                variant="secondary"
                data-testid="focus-selected-project-btn"
                iconLeft={<Icon name="target" className="h-3 w-3" aria-hidden="true" />}
                onClick={() => enterProjectFocus(projectFilter)}
              >
                Focus {focusedProjectMeta.name}
              </Button>
            )}
            {approvalsSummary.total > 0 && (
              <button
                type="button"
                data-testid="needs-approvals-banner"
                onClick={() => store.getState().navigate({ kind: "approvals", agentId })}
                className={cn(
                  "inline-flex h-6.5 items-center gap-1.5 rounded-full border px-2.5 text-caption font-medium transition-colors",
                  approvalsSummary.yours > 0
                    ? "border-[var(--eh-danger)]/35 bg-[var(--eh-danger-soft)]/70 text-[var(--eh-danger-text)] hover:bg-[var(--eh-danger-soft)]"
                    : "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)]",
                )}
              >
                <Icon name="shield-alert" className="h-3 w-3 shrink-0" aria-hidden="true" />
                <span>Approvals · {approvalsSummary.yours}</span>
                <Icon name="chevron-right" className="h-3 w-3 shrink-0" aria-hidden="true" />
              </button>
            )}
          </div>
        </div>
      )}

      {/* Project Focus Mode Banner */}
      {isFocused && focusedProjectMeta && (
        <div
          data-testid="project-focus-banner"
          className="relative z-20 flex flex-wrap items-center justify-between gap-3 border-b border-[var(--eh-text)]/25 bg-[var(--eh-selected-bg)]/55 px-4 py-2"
        >
          <div className="flex items-center gap-3">
            <span className="inline-flex items-center gap-1.5 text-caption font-semibold text-[var(--eh-text)]">
              <Icon name="target" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span>
                Focus: {focusedProjectMeta.name} ·{" "}
                {splitSections.orderedActiveItems.length === 0
                  ? "Clear"
                  : `${splitSections.orderedActiveItems.length} ${splitSections.orderedActiveItems.length === 1 ? "item" : "items"}`}
              </span>
            </span>

            <div aria-hidden="true" className="h-1.5 w-16 overflow-hidden rounded-full bg-[var(--eh-border)]">
              <div className={PROG_FILL_CLS} style={{ width: `${focusedPct}%` }} />
            </div>

            <span className="text-caption text-[var(--eh-text-muted)] tabular-nums">
              {focusedDoneCount}/{focusedTotalInitial} handled
            </span>
          </div>

          <div ref={parkedPopoverRef} className="relative flex items-center gap-2">
            {parkedSummary.projectCount > 0 ? (
              <button
                type="button"
                data-testid="parked-switcher-btn"
                aria-expanded={parkedSwitcherOpen}
                onClick={() => setParkedSwitcherOpen((prev) => !prev)}
                className="inline-flex h-6.5 items-center gap-1.5 rounded-full border border-[var(--eh-border)] bg-[var(--eh-bg)] px-2.5 text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-surface-raised)] hover:text-[var(--eh-text)]"
              >
                <span>
                  {parkedSummary.projectCount} other {parkedSummary.projectCount === 1 ? "project" : "projects"} parked (
                  {parkedSummary.itemCount} {parkedSummary.itemCount === 1 ? "item" : "items"})
                </span>
                <Icon name="chevron-down" className="h-3 w-3 shrink-0" aria-hidden="true" />
              </button>
            ) : (
              <span className="text-caption text-[var(--eh-text-muted)]">All other projects clear</span>
            )}

            {parkedSwitcherOpen && (
              <div
                data-testid="parked-switcher-popover"
                className="absolute top-full right-0 z-30 mt-1.5 flex w-72 flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-heavy)] bg-[var(--eh-surface-popover)] p-1.5 shadow-[var(--eh-shadow-lg)]"
              >
                <div className="px-2 py-1 text-micro font-semibold uppercase tracking-[0.045em] text-[var(--eh-text-faint)]">
                  Switch focused project
                </div>
                {parkedSummary.projects.map((entry) => (
                  <button
                    key={entry.projectKey}
                    type="button"
                    data-testid={`parked-switch-${entry.projectKey}`}
                    onClick={() => enterProjectFocus(entry.projectKey)}
                    className={cn(PARKED_ROW_CLS, "text-[var(--eh-text)]")}
                  >
                    <span className="flex min-w-0 items-center gap-2">
                      <span aria-hidden="true" style={{ backgroundColor: goalDotVar(entry.goalId) }} className={GOAL_DOT_CLS} />
                      <span className="truncate font-medium">{entry.name}</span>
                    </span>
                    <span className="inline-flex shrink-0 items-center gap-1.5 text-micro text-[var(--eh-text-faint)]">
                      <span>{entry.urgencyHint}</span>
                      <Badge tone="neutral" className="px-1.5 py-0 text-micro">
                        {entry.count}
                      </Badge>
                    </span>
                  </button>
                ))}
                <div className="my-0.5 h-px bg-[var(--eh-border-subtle)]" />
                <button
                  type="button"
                  onClick={exitProjectFocus}
                  className={cn(PARKED_ROW_CLS, "justify-start text-[var(--eh-text-muted)]")}
                >
                  <Icon name="layers" className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>Show all projects</span>
                </button>
              </div>
            )}

            <Button size="sm" variant="secondary" data-testid="exit-project-focus" onClick={exitProjectFocus}>
              Exit Focus
            </Button>
          </div>
        </div>
      )}

      {/* Split-Queue Body */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        {/* Left Queue Column */}
        {showLeftQueueAside && (
          <aside
            aria-label="Project-blocked decision queue"
            className="flex h-full w-[320px] shrink-0 flex-col gap-3.5 overflow-y-auto border-r border-[var(--eh-border)] bg-[var(--eh-bg)] px-2.5 py-3 md:w-[344px]"
          >
            {/* Blocking Now group (in All view) */}
            {!activeSingleProjectKey && splitSections.blockingItems.length > 0 && (
              <div data-testid="needs-group-blocking" className="flex flex-col gap-1">
                <div className="flex items-center justify-between px-2 py-1 text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">
                  <span className="inline-flex items-center gap-1.5">
                    <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]" />
                    <span>Blocking now</span>
                  </span>
                  <span className="tabular-nums">{splitSections.blockingItems.length}</span>
                </div>
                {splitSections.blockingItems.map(renderQueueRow)}
              </div>
            )}

            {/* Project Blocks */}
            {activeSingleProjectKey ? (
              <div data-testid="focused-queue-block" className="flex flex-col gap-1">
                <div className="flex items-center justify-between px-2 py-1">
                  <span className={SECTION_HEAD_CLS}>
                    <span aria-hidden="true" style={{ backgroundColor: goalDotVar(focusedProjectMeta?.goalId) }} className={GOAL_DOT_CLS} />
                    <span className="truncate">{focusedProjectMeta?.name}</span>
                  </span>
                  {isFocused ? (
                    <Badge tone={splitSections.orderedActiveItems.length === 0 ? "success" : "accent"} className="px-1.5 py-0 text-micro">
                      {splitSections.orderedActiveItems.length === 0 ? "Clear" : `${splitSections.orderedActiveItems.length} left`}
                    </Badge>
                  ) : (
                    renderFocusHeaderBtn(activeSingleProjectKey)
                  )}
                </div>

                {splitSections.orderedActiveItems.length > 0 ? (
                  splitSections.orderedActiveItems.map(renderQueueRow)
                ) : focusedHandledDecisions.length > 0 ? (
                  focusedHandledDecisions.map((d) => (
                    <div key={d.id} className="flex flex-col gap-1 rounded-[var(--eh-radius-row)] px-2.5 py-2 opacity-75">
                      <div className="flex items-center justify-between text-micro text-[var(--eh-text-faint)]">
                        <span className="inline-flex items-center gap-1.5 font-mono">
                          <Icon name="check-circle" className="h-3 w-3 text-[var(--eh-success)]" aria-hidden="true" />
                          <span>{d.key}</span>
                        </span>
                        <Icon name="check" className="h-3 w-3 text-[var(--eh-success)]" aria-hidden="true" />
                      </div>
                      <div className="truncate text-caption font-medium text-[var(--eh-text)]">{d.title}</div>
                      <div className="truncate text-micro text-[var(--eh-text-muted)]">{d.outcomeLabel}</div>
                    </div>
                  ))
                ) : (
                  <div className="px-2.5 py-2 text-caption text-[var(--eh-text-muted)]">No matching items in this filter.</div>
                )}
              </div>
            ) : (
              splitSections.projectBlocks.map((block) => (
                <div key={block.projectKey} data-testid={`project-block-${block.projectKey}`} className="group/proj flex flex-col gap-1">
                  <div className="flex items-center justify-between gap-2 px-2 py-1">
                    <span className={SECTION_HEAD_CLS}>
                      <span aria-hidden="true" style={{ backgroundColor: goalDotVar(block.goalId) }} className={GOAL_DOT_CLS} />
                      <span className="truncate">{block.name}</span>
                      <span className="shrink-0 font-normal whitespace-nowrap text-[var(--eh-text-faint)] tabular-nums">
                        {block.nonBlockers.length}
                        {block.blockingCount > 0 ? ` · +${block.blockingCount} blocking` : ""}
                      </span>
                    </span>
                    {renderFocusHeaderBtn(block.projectKey, true)}
                  </div>
                  {block.nonBlockers.map(renderQueueRow)}
                </div>
              ))
            )}

            {/* Folded Later Accordion */}
            {!isFocused && splitSections.laterItems.length > 0 && (
              <div className="overflow-hidden rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)]">
                <button
                  type="button"
                  data-testid="later-accordion"
                  aria-expanded={laterOpen}
                  onClick={() => setLaterOpen((prev) => !prev)}
                  className="flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
                >
                  <span>Later ({splitSections.laterItems.length})</span>
                  <span className="inline-flex items-center gap-1.5">
                    <Badge tone="neutral" className="px-1.5 py-0 text-micro">
                      Quiet
                    </Badge>
                    <Icon name={laterOpen ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5" aria-hidden="true" />
                  </span>
                </button>
                {laterOpen && (
                  <div
                    data-testid="later-body"
                    className="flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-1.5"
                  >
                    {splitSections.laterItems.map(renderQueueRow)}
                  </div>
                )}
              </div>
            )}
          </aside>
        )}

        {/* Right Detail Stage */}
        <section aria-label="Decision surface" className="min-w-0 flex-1 overflow-y-auto bg-[var(--eh-bg)] px-7 py-5">
          <div className="mx-auto flex max-w-[740px] flex-col gap-4">
            {singleProjectCleared && focusedProjectMeta && activeSingleProjectKey ? (
              renderClosure()
            ) : effectiveSelectedItem ? (
              renderDecisionSurface(effectiveSelectedItem)
            ) : (
              <EmptyState
                icon={
                  weightFilter !== "all" ? (
                    <Icon name="layers" className="h-5 w-5" />
                  ) : (
                    <Icon name="check-circle" className="h-5 w-5 text-[var(--eh-success)]" />
                  )
                }
                title={weightFilter !== "all" ? "No matching decisions in this filter" : "Nothing waiting on you"}
                description={
                  weightFilter !== "all"
                    ? "Switch Decision Weight back to All to inspect the rest of your queue."
                    : `Decisions, draft approvals, and blocked ${emberName} asks will appear here as soon as input is needed.`
                }
                action={
                  weightFilter !== "all" ? (
                    <Button size="sm" variant="secondary" onClick={() => setWeightFilter("all")}>
                      Show all weights
                    </Button>
                  ) : undefined
                }
              />
            )}
          </div>
        </section>
      </div>

      {/* Focus Sweep Overlay */}
      {focusSweepOpen && (
        <div data-testid="focus-sweep-overlay" className="absolute inset-0 z-30 flex flex-col overflow-hidden bg-[var(--eh-bg)]">
          <div className={cn(BAR_CLS, "h-12 shrink-0 gap-3 border-b border-[var(--eh-border)] px-6")}>
            <div className="flex items-center gap-3">
              <Badge tone="accent" icon={<Icon name="target" className="h-3 w-3" aria-hidden="true" />}>
                {isFocused && focusedProjectMeta ? `Focus: ${focusedProjectMeta.name}` : "Focus Sweep"}
              </Badge>
              <span className="text-caption font-medium text-[var(--eh-text-muted)] tabular-nums">
                {singleProjectCleared && focusedProjectMeta
                  ? `${focusedProjectMeta.name} is clear`
                  : sweepPool.length === 0
                    ? "Urgent queue clear"
                    : `Card ${clampedSweepIdx + 1} of ${sweepPool.length} ${isFocused ? "in project" : "urgent"}`}
              </span>
              <div aria-hidden="true" className="hidden h-1 w-36 overflow-hidden rounded-full bg-[var(--eh-surface-raised)] sm:block">
                <div
                  className={PROG_FILL_CLS}
                  style={{
                    width: `${sweepPool.length === 0 ? 100 : Math.round(((clampedSweepIdx + 1) / sweepPool.length) * 100)}%`,
                  }}
                />
              </div>
            </div>

            <div className="flex items-center gap-1.5">
              {isFocused && (
                <Button size="sm" variant="ghost" onClick={() => setFocusedProjectKey(null)}>
                  All projects
                </Button>
              )}
              <Button
                size="sm"
                variant="ghost"
                disabled={clampedSweepIdx <= 0}
                iconLeft={<Icon name="chevron-left" className="h-3.5 w-3.5" aria-hidden="true" />}
                onClick={() => moveSweep(-1)}
              >
                Prev
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={clampedSweepIdx >= sweepPool.length - 1}
                iconRight={<Icon name="chevron-right" className="h-3.5 w-3.5" aria-hidden="true" />}
                onClick={() => moveSweep(1)}
              >
                Next
              </Button>
              <Button size="sm" variant="secondary" shortcut="Esc" data-testid="exit-focus-sweep" onClick={closeSweep}>
                Exit
              </Button>
            </div>
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto px-6 py-7">
            <div className="mx-auto max-w-[680px]">
              {singleProjectCleared && focusedProjectMeta && activeSingleProjectKey ? (
                renderClosure()
              ) : activeSweepItem ? (
                renderDecisionSurface(activeSweepItem)
              ) : (
                <EmptyState
                  data-testid="inbox-zero-state"
                  icon={<Icon name="check-circle" className="h-6 w-6 text-[var(--eh-success)]" />}
                  title="Inbox Zero — urgent queue clear"
                  description="Lower-horizon asks remain calmly scheduled in your main queue."
                  action={
                    <Button size="sm" variant="primary" onClick={closeSweep}>
                      Back to workspace
                    </Button>
                  }
                />
              )}
            </div>
          </div>

          <div className="flex shrink-0 flex-wrap items-center justify-center gap-4 border-t border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-4 py-2 text-caption text-[var(--eh-text-faint)]">
            {SWEEP_SHORTCUTS.map(([kbd, label]) => (
              <span key={kbd} className="inline-flex items-center gap-1.5">
                <kbd className="rounded border border-[var(--eh-border)] bg-[var(--eh-bg)] px-1.5 py-0.5 font-mono text-micro">{kbd}</kbd>
                <span>{label}</span>
              </span>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
