import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { AccountPickerBlock, Approval, ApprovalDecision } from "@/api/types.ts";
import { useToast } from "@/design-system/index.ts";
import { UNDO_WINDOW_MS, UndoStrip } from "@/design-system/primitives/UndoStrip.tsx";
import { usePhase3Client } from "@/features/phase3Data.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { approvalNeedsFullReview, roomApprovals, roomQuestions, type RoomQuestion } from "./agentSurfaces.ts";
import { NeedsYouCard, QuestionCard, ResolvedRow } from "./HumanLoopCards.tsx";
import { inlineDecisionTaskIds } from "../decisionCards.ts";

type Resolution = { key: string; outcome: "approved" | "rejected" | "answered"; label: string };
type PendingUndo = { key: string; label: string; remainingSec: number; commit: () => void };

export interface RoomAsksProps {
  roomId: number;
  /** Puts text into the composer and focuses it (the "reply to change anything" and "Describe something else" paths). */
  onPrefill: (text: string) => void;
}

function approvalContext(approval: Approval): string | null {
  const parts = [approval.target, approval.text?.replace(/\s+/g, " ").trim()].filter((p): p is string => Boolean(p));
  return parts.length > 0 ? parts.join(" · ") : null;
}

/**
 * Human-in-the-loop asks for this room, one at a time above the composer: a pending approval first
 * ("Needs you"), then a task question with choices. Tier 1/2 approvals show a 5s mint Undo strip before committing.
 */
export function RoomAsks({ roomId, onPrefill }: RoomAsksProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();
  const approvals = useWorkspace((s) => s.state?.approvals);
  const agents = useWorkspace((s) => s.state?.agents);
  const rooms = useWorkspace((s) => s.state?.rooms);
  const working = useWorkspace((s) => s.state?.working);
  const asksInline = useWorkspace((s) => {
    const latest = s.roomMessages[roomId]?.at(-1);
    return Boolean(
      latest &&
      !latest.mine &&
      latest.blocks?.some((b) => b.kind === "account_picker" && !(b.payload as AccountPickerBlock).resolvedConnectionId),
    );
  });
  const roomMsgs = useWorkspace((s) => s.roomMessages[roomId]);
  const inlineTaskIds = useMemo(() => inlineDecisionTaskIds(roomMsgs), [roomMsgs]);

  const [done, setDone] = useState<Record<string, true>>({});
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [resolved, setResolved] = useState<Resolution | null>(null);
  const [pendingUndo, setPendingUndo] = useState<PendingUndo | null>(null);
  const undoTimerRef = useRef<{ timeout: number; interval: number } | null>(null);

  const clearUndoTimers = useCallback(() => {
    if (!undoTimerRef.current) return;
    window.clearTimeout(undoTimerRef.current.timeout);
    window.clearInterval(undoTimerRef.current.interval);
    undoTimerRef.current = null;
  }, []);

  useEffect(() => () => clearUndoTimers(), [clearUndoTimers]);

  const mainRoomId = useMemo(() => (rooms && rooms.length > 0 ? (listSidebarRooms(rooms, agents).mainRoom?.id ?? 1) : 1), [rooms, agents]);
  const pendingApprovals = useMemo(
    () => roomApprovals(approvals, agents, roomId, mainRoomId).filter((a) => !done[`a${a.id}`]),
    [approvals, agents, roomId, mainRoomId, done],
  );
  const questions = useMemo(
    () => roomQuestions(working, rooms, roomId, mainRoomId).filter((q) => !done[`q${q.id}`] && !inlineTaskIds.has(q.taskId)),
    [working, rooms, roomId, mainRoomId, done, inlineTaskIds],
  );

  const settle = useCallback((key: string, outcome: Resolution["outcome"], label: string) => {
    setDone((prev) => ({ ...prev, [key]: true }));
    setResolved({ key, outcome, label });
  }, []);

  const decide = useCallback(
    async (approval: Approval, decision: ApprovalDecision) => {
      const key = `a${approval.id}`;
      setBusyKey(key);
      try {
        if (client) {
          await client.decideApproval(approval.id, decision, approval.payloadHash);
          await store.getState().refreshRoomState();
        }
        settle(key, decision === "approve" ? "approved" : "rejected", `${decision === "approve" ? "Approved" : "Rejected"} · just now`);
      } catch (err) {
        setDone((prev) => {
          const next = { ...prev };
          delete next[key];
          return next;
        });
        pushToast({
          tone: "danger",
          title: "Could not record the decision",
          description: err instanceof Error ? err.message : "Request failed",
        });
      } finally {
        setBusyKey(null);
      }
    },
    [client, pushToast, settle, store],
  );

  const queueApproveWithUndo = useCallback(
    (approval: Approval) => {
      const key = `a${approval.id}`;
      clearUndoTimers();
      setDone((prev) => ({ ...prev, [key]: true }));
      const startedAt = Date.now();
      const summary = approval.summary || approval.target || "action";
      const commit = () => {
        clearUndoTimers();
        setPendingUndo(null);
        decide(approval, "approve").catch(() => undefined);
      };
      setPendingUndo({ key, label: `Approved · ${summary}`, remainingSec: UNDO_WINDOW_MS / 1000, commit });
      const interval = window.setInterval(() => {
        const left = Math.max(0, (UNDO_WINDOW_MS - (Date.now() - startedAt)) / 1000);
        setPendingUndo((cur) => (cur && cur.key === key ? { ...cur, remainingSec: left } : cur));
      }, 250);
      const timeout = window.setTimeout(commit, UNDO_WINDOW_MS);
      undoTimerRef.current = { timeout, interval };
    },
    [clearUndoTimers, decide],
  );

  const cancelUndo = useCallback(() => {
    if (!pendingUndo) return;
    const { key } = pendingUndo;
    clearUndoTimers();
    setPendingUndo(null);
    setDone((prev) => {
      const next = { ...prev };
      delete next[key];
      return next;
    });
  }, [clearUndoTimers, pendingUndo]);

  const answer = async (q: RoomQuestion, choice: string) => {
    const key = `q${q.id}`;
    setBusyKey(key);
    try {
      if (client) {
        await client.applySettings({ taskDecide: q.taskId, choice });
        await store.getState().refreshRoomState();
      }
      settle(key, "answered", `Answered · ${choice}`);
    } catch (err) {
      pushToast({ tone: "danger", title: "Could not send the answer", description: err instanceof Error ? err.message : "Request failed" });
    } finally {
      setBusyKey(null);
    }
  };

  const approval = pendingApprovals[0];
  const question = approval ? undefined : questions[0];
  // One ask at a time: while the latest reply asks inline (which account to use), the room's other asks wait behind it.
  if (asksInline) return null;
  if (!approval && !question && !resolved && !pendingUndo) return null;

  return (
    <div data-testid="room-asks" className="flex shrink-0 flex-col gap-2 px-4 pb-2">
      {pendingUndo ? (
        <UndoStrip
          label={pendingUndo.label}
          remainingSec={pendingUndo.remainingSec}
          onUndo={cancelUndo}
          testId="hitl-resolved"
          outcome="approved"
          className="mx-auto w-full max-w-column"
        />
      ) : (
        resolved && <ResolvedRow outcome={resolved.outcome} label={resolved.label} />
      )}
      {approval && (
        <NeedsYouCard
          key={approval.id}
          headline={approval.summary || approval.target || "Approve this action"}
          context={approvalContext(approval)}
          agentName={approval.agentName ?? approval.agent}
          agentRole={castRoleFor({ id: approval.agent, name: approval.agentName })}
          askedAt={approval.createdAt}
          needsFullReview={approvalNeedsFullReview(approval)}
          busy={busyKey === `a${approval.id}`}
          onApprove={() => {
            if (approvalNeedsFullReview(approval)) {
              store.getState().navigate({ kind: "approval", approvalId: approval.id });
              return;
            }
            queueApproveWithUndo(approval);
          }}
          onReject={() => {
            decide(approval, "reject").catch(() => undefined);
          }}
          onReview={() => store.getState().navigate({ kind: "approval", approvalId: approval.id })}
        />
      )}
      {question && (
        <QuestionCard
          key={question.id}
          question={question.question}
          options={question.options}
          position={{ index: 1, total: questions.length }}
          busy={busyKey === `q${question.id}`}
          onAnswer={(choice) => {
            answer(question, choice).catch(() => undefined);
          }}
          onDescribe={() => onPrefill(`About "${question.question}": `)}
          onSkip={() => setDone((prev) => ({ ...prev, [`q${question.id}`]: true }))}
        />
      )}
    </div>
  );
}
