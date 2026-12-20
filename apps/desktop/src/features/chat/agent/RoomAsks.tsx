import { useMemo, useState } from "react";
import type { AccountPickerBlock, Approval, ApprovalDecision } from "@/api/types.ts";
import { useToast } from "@/design-system/index.ts";
import { usePhase3Client } from "@/features/phase3Data.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { approvalNeedsFullReview, roomApprovals, roomQuestions, type RoomQuestion } from "./agentSurfaces.ts";
import { NeedsYouCard, QuestionCard, ResolvedRow } from "./HumanLoopCards.tsx";

type Resolution = { key: string; outcome: "approved" | "rejected" | "answered"; label: string };

export interface RoomAsksProps {
  roomId: number;
  /** Puts text into the composer and focuses it (the "reply to change anything" and "Describe something else" paths). */
  onPrefill: (text: string) => void;
}

function approvalContext(approval: Approval): string | null {
  const who = approval.agentName ?? approval.agent;
  const parts = [approval.target, approval.text?.replace(/\s+/g, " ").trim()].filter((p): p is string => Boolean(p));
  return parts.length > 0 ? `${who} · ${parts.join(" · ")}` : who;
}

/**
 * Human-in-the-loop asks for this room, one at a time above the composer: a pending approval first
 * ("Needs you"), then a task question with choices. Answered asks collapse to a resolved row.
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

  const [done, setDone] = useState<Record<string, true>>({});
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [resolved, setResolved] = useState<Resolution | null>(null);

  const mainRoomId = useMemo(() => (rooms && rooms.length > 0 ? (listSidebarRooms(rooms, agents).mainRoom?.id ?? 1) : 1), [rooms, agents]);
  const pendingApprovals = useMemo(
    () => roomApprovals(approvals, agents, roomId, mainRoomId).filter((a) => !done[`a${a.id}`]),
    [approvals, agents, roomId, mainRoomId, done],
  );
  const questions = useMemo(
    () => roomQuestions(working, rooms, roomId, mainRoomId).filter((q) => !done[`q${q.id}`]),
    [working, rooms, roomId, mainRoomId, done],
  );

  const settle = (key: string, outcome: Resolution["outcome"], label: string) => {
    setDone((prev) => ({ ...prev, [key]: true }));
    setResolved({ key, outcome, label });
  };

  const decide = async (approval: Approval, decision: ApprovalDecision) => {
    const key = `a${approval.id}`;
    setBusyKey(key);
    try {
      if (client) {
        await client.decideApproval(approval.id, decision, approval.payloadHash);
        await store.getState().refreshRoomState();
      }
      settle(key, decision === "approve" ? "approved" : "rejected", `${decision === "approve" ? "Approved" : "Rejected"} · just now`);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "Could not record the decision",
        description: err instanceof Error ? err.message : "Request failed",
      });
    } finally {
      setBusyKey(null);
    }
  };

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
  if (!approval && !question && !resolved) return null;

  return (
    <div data-testid="room-asks" className="flex shrink-0 flex-col gap-2 px-4 pb-2">
      {resolved && <ResolvedRow outcome={resolved.outcome} label={resolved.label} />}
      {approval && (
        <NeedsYouCard
          key={approval.id}
          headline={approval.summary || approval.target || "Approve this action"}
          context={approvalContext(approval)}
          needsFullReview={approvalNeedsFullReview(approval)}
          busy={busyKey === `a${approval.id}`}
          onApprove={() => {
            decide(approval, "approve").catch(() => undefined);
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
