// License: PolyForm-Noncommercial-1.0.0

import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import type { AssignmentRole, CheckKind, ThreadDetail, WorkItemDetail } from "@opensecond/api-types";
import { isWorkItemRefusalError, WORK_ITEM_ERROR_CODES } from "@opensecond/client-api/workItems";
import { apiErrorCode } from "@/api/client/errors.ts";
import {
  buildWorkItemMetaIndex,
  PR5_BOARD_STAGES,
  PR5_STAGE_LABELS,
  projectPr5IssueDetail,
  type Pr5AmberBoxButton,
  type Pr5FinishLinePartView,
} from "@opensecond/client-sync/workItemPresentation";
import { Button, CastTile, DropdownMenu, Icon, IconButton, Input, cn, useToast, type MenuEntry } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { decideIssue } from "./decideIssue.ts";
import { WorkItemGlyph } from "./WorkItemGlyph.tsx";

export interface IssueDetailPanelProps {
  threadId: number;
  hostRoomId: number;
  onSelectThread: (threadId: number) => void;
  onClose: () => void;
  onMutated: () => void;
}

type InlineEditor =
  | null
  | { kind: "ask_changes" }
  | { kind: "add_work" }
  | { kind: "assign" }
  | { kind: "add_check" }
  | { kind: "waive_check"; targetThreadId: number; checkId: number; label: string }
  | { kind: "add_relation" };

const REFUSAL_CODES = new Set<string>(Object.values(WORK_ITEM_ERROR_CODES));

function isDesktopWorkItemRefusal(err: unknown): boolean {
  const code = apiErrorCode(err);
  if (code && REFUSAL_CODES.has(code)) return true;
  return isWorkItemRefusalError(err);
}

function errorText(err: unknown): string {
  if (err instanceof Error && err.message.trim()) return err.message;
  return "Could not update this issue.";
}

function PartNode({ part }: { part: Pr5FinishLinePartView }) {
  const dashed = part.faceTone === "todo" || part.faceTone === "x";
  const ringCls =
    part.faceTone === "done" || part.faceTone === "go"
      ? "iss-part-node-ok"
      : part.faceTone === "hand"
        ? "iss-part-node-hand"
        : part.faceTone === "need"
          ? "iss-part-node-need"
          : "";
  return (
    <span className={cn("iss-part-node", dashed && "iss-part-node-dashed", ringCls)}>
      <span className={cn("flex items-center justify-center", dashed && "opacity-50")}>
        {part.lead ? (
          <CastTile role={castRoleFor({ id: part.lead.agentId ?? "main", name: part.lead.displayName })} size={31} radius={999} />
        ) : (
          <WorkItemGlyph state="q" size={20} />
        )}
      </span>
      {part.cornerGlyph && (
        <span className="absolute -right-[5px] -bottom-[5px] rounded-full border-2 border-[var(--eh-bg)] bg-[var(--eh-bg)]">
          <WorkItemGlyph state={part.cornerGlyph} size={13} />
        </span>
      )}
    </span>
  );
}

/**
 * 440px right slide-over finish-line detail panel matching Doop `C37X2i8KBN` / `l_vvZ0M47M` (PR 5 scope only).
 */
export function IssueDetailPanel({ threadId, hostRoomId, onSelectThread, onClose, onMutated }: IssueDetailPanelProps) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();

  const [thread, setThread] = useState<ThreadDetail | null>(null);
  const [detail, setDetail] = useState<WorkItemDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [editor, setEditor] = useState<InlineEditor>(null);
  const [textInput, setTextInput] = useState("");
  const [messageText, setMessageText] = useState("");

  // Management form states
  const [assignAgentId, setAssignAgentId] = useState("");
  const [assignRole, setAssignRole] = useState<AssignmentRole>("contributor");
  const [checkKind, setCheckKind] = useState<CheckKind>("artifact_attached");
  const [checkLabel, setCheckLabel] = useState("");
  const [relationTarget, setRelationTarget] = useState("");
  const [relationKind, setRelationKind] = useState<"depends_on" | "regression_of">("depends_on");

  const loadSeqRef = useRef(0);
  const activeThreadIdRef = useRef(threadId);
  activeThreadIdRef.current = threadId;

  const loadDetail = useCallback(async () => {
    const reqSeq = ++loadSeqRef.current;
    const reqThreadId = threadId;
    if (!client?.workItems) {
      if (loadSeqRef.current === reqSeq && activeThreadIdRef.current === reqThreadId) {
        setLoading(false);
      }
      return;
    }
    setLoading(true);
    setLoadError(null);
    try {
      const res = await client.workItems.getThread(reqThreadId);
      if (loadSeqRef.current !== reqSeq || activeThreadIdRef.current !== reqThreadId) return;
      setThread(res);
      setDetail(res.workItemDetail ?? null);
    } catch (err) {
      if (loadSeqRef.current !== reqSeq || activeThreadIdRef.current !== reqThreadId) return;
      setLoadError(errorText(err));
    } finally {
      if (loadSeqRef.current === reqSeq && activeThreadIdRef.current === reqThreadId) {
        setLoading(false);
      }
    }
  }, [client, threadId]);

  useEffect(() => {
    setThread(null);
    setDetail(null);
    setLoadError(null);
    setEditor(null);
    setTextInput("");
    setMessageText("");
    loadDetail().catch(() => undefined);
    return () => {
      loadSeqRef.current += 1;
    };
  }, [loadDetail]);

  const metaIndex = useMemo(
    () =>
      buildWorkItemMetaIndex({
        threads: thread ? [thread] : [],
        issues: state?.issues,
        rooms: state?.rooms,
      }),
    [state?.issues, state?.rooms, thread],
  );

  const meta = metaIndex.byThreadId.get(threadId) ?? (detail?.key ? metaIndex.byKey.get(detail.key.toLowerCase()) : undefined);
  const chiefName = state?.emberName?.name?.trim() || "Maya";

  const view = useMemo(() => (detail ? projectPr5IssueDetail(detail, meta, { chiefName }) : null), [chiefName, detail, meta]);

  const runMutation = async (fn: (activeClient: NonNullable<typeof client>) => Promise<WorkItemDetail | void>, successMsg?: string) => {
    if (!client?.workItems || busy) return;
    const reqThreadId = threadId;
    setBusy(true);
    try {
      const updated = await fn(client);
      if (activeThreadIdRef.current === reqThreadId) {
        if (updated) {
          setDetail(updated);
        } else {
          await loadDetail();
        }
        setEditor(null);
        setTextInput("");
      }
      if (successMsg) pushToast({ title: successMsg, tone: "success" });
      onMutated();
    } catch (err) {
      pushToast({
        title: isDesktopWorkItemRefusal(err) ? "Blocked by proof rules" : "Action failed",
        description: errorText(err),
        tone: "danger",
      });
    } finally {
      setBusy(false);
    }
  };

  const handleAmberButton = (btn: Pr5AmberBoxButton) => {
    if (!client?.workItems || !detail) return;
    if (btn.action === "accept") {
      runMutation(async (c) => {
        const res = await c.workItems.accept(threadId, {});
        return res.workItem;
      }, "Accepted").catch(() => undefined);
      return;
    }
    if (btn.action === "ask_changes") {
      setTextInput("");
      setEditor({ kind: "ask_changes" });
      return;
    }
    if (btn.action === "cancel_issue") {
      runMutation(async (c) => {
        const res = await c.workItems.transitionStage(threadId, { stage: "canceled", reason: "Canceled by owner" });
        return res.workItem;
      }, "Issue cancelled").catch(() => undefined);
      return;
    }
    if (btn.action === "add_work") {
      setTextInput("");
      setEditor({ kind: "add_work" });
      return;
    }
    if (btn.action === "pick_choice" && btn.choice) {
      const choice = btn.choice;
      runMutation(async (c) => {
        const taskId = meta?.taskId ?? thread?.work?.taskId;
        if (taskId != null) {
          await decideIssue(store, { taskId, threadRoom: threadId }, choice);
        } else {
          await c.sendThreadMessage(threadId, { text: choice });
        }
        const hasPendingOwnerCheck = detail.proofChecks.some((chk) => chk.kind === "owner_accepted" && chk.status === "pending");
        if (hasPendingOwnerCheck) {
          const accepted = await c.workItems.accept(threadId, { note: choice });
          return accepted.workItem;
        }
        const refreshed = await c.workItems.getThread(threadId);
        return refreshed.workItemDetail ?? undefined;
      }, `Picked ${choice}`).catch(() => undefined);
    }
  };

  const handleSubmitMessage = (e: FormEvent) => {
    e.preventDefault();
    const text = messageText.trim();
    if (!text || !client) return;
    runMutation(async (c) => {
      await c.sendThreadMessage(threadId, { text });
      setMessageText("");
    }, "Sent").catch(() => undefined);
  };

  const menuItems: MenuEntry[] = [
    {
      id: "assign",
      label: "Assign lead or helper…",
      icon: <Icon name="users" className="h-3.5 w-3.5" />,
      onSelect: () => {
        setAssignAgentId(state?.agents?.[0]?.id ?? "");
        setEditor({ kind: "assign" });
      },
    },
    {
      id: "add-check",
      label: "Add proof check…",
      icon: <Icon name="check" className="h-3.5 w-3.5" />,
      onSelect: () => {
        setCheckLabel("");
        setEditor({ kind: "add_check" });
      },
    },
    {
      id: "add-relation",
      label: "Link dependency or regression…",
      icon: <Icon name="git-branch" className="h-3.5 w-3.5" />,
      onSelect: () => {
        setRelationTarget("");
        setEditor({ kind: "add_relation" });
      },
    },
    {
      id: "open-chat",
      label: "Open thread chat",
      icon: <Icon name="message" className="h-3.5 w-3.5" />,
      onSelect: () => store.getState().selectRoom(threadId),
    },
    ...(view?.canCancel
      ? [
          { kind: "separator" as const, id: "sep-cancel" },
          {
            id: "cancel-issue",
            label: "Cancel issue",
            icon: <Icon name="x" className="h-3.5 w-3.5" />,
            danger: true,
            onSelect: () => {
              runMutation(async (c) => {
                const res = await c.workItems.transitionStage(threadId, { stage: "canceled", reason: "Canceled by owner" });
                return res.workItem;
              }, "Issue cancelled").catch(() => undefined);
            },
          },
        ]
      : []),
  ];

  const enabledAgents = useMemo(() => (state?.agents ?? []).filter((a) => a.enabled), [state?.agents]);

  return (
    <aside data-testid="issue-detail-panel" aria-label={view ? `${view.key} details` : "Issue details"} className="iss-panel">
      <div className="flex h-16 shrink-0 items-center justify-between border-b border-[var(--iss-card-border)] px-6">
        <span className="text-header font-semibold tracking-[-0.015em] text-[var(--eh-text)]">{view?.key ?? `Thread ${threadId}`}</span>
        <div className="flex items-center gap-1">
          {view && (
            <DropdownMenu
              align="end"
              aria-label="Issue actions"
              items={menuItems}
              trigger={({ toggle, ...aria }) => (
                <IconButton
                  size="sm"
                  variant="ghost"
                  data-testid="issue-detail-menu"
                  aria-label="Issue actions"
                  icon={<Icon name="more-horizontal" className="h-4 w-4" />}
                  onClick={toggle}
                  {...aria}
                />
              )}
            />
          )}
          <IconButton
            size="sm"
            variant="ghost"
            data-testid="issue-detail-close"
            aria-label="Close issue panel"
            icon={<Icon name="x" className="h-4 w-4" />}
            onClick={onClose}
          />
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
        {loading ? (
          <p className="text-body text-[var(--iss-faint)]">Loading issue…</p>
        ) : loadError || !view ? (
          <p className="text-body text-[var(--iss-faint)]">{loadError ?? "No finish-line details are saved for this issue yet."}</p>
        ) : (
          <>
            {/* 4-step stage bar (all green strictly on verified Done) */}
            <div className="mb-[18px] flex gap-[5px]" data-testid="issue-stage-bar" data-tone={view.stageBarTone}>
              {PR5_BOARD_STAGES.map((st, idx) => {
                const isCurrent = idx === view.stageIndex;
                const filled = view.stageIndex >= 0 && idx <= view.stageIndex;
                const barColor =
                  view.stageBarTone === "verified_done" ? "var(--iss-ok)" : filled ? "var(--eh-text)" : "var(--iss-card-border)";
                return (
                  <div
                    key={st}
                    className={cn(
                      "flex-1 text-caption",
                      isCurrent ? "font-semibold text-[var(--eh-text)]" : "font-medium text-[var(--iss-faint)]",
                    )}
                  >
                    <span className="mb-1.5 block h-1 rounded-full" style={{ backgroundColor: barColor }} />
                    {PR5_STAGE_LABELS[st]}
                  </div>
                );
              })}
            </div>

            <h2 className="text-card-title leading-[29px] font-semibold tracking-[-0.032em] text-balance text-[var(--eh-text)]">
              {view.title}
            </h2>

            {view.amberBox ? (
              <div data-testid="issue-amber-box" data-kind={view.amberBox.kind} className="iss-ask-box mt-4">
                <b className="block text-header font-semibold text-[var(--iss-sun)]">{view.amberBox.title}</b>
                {view.amberBox.body && <p className="mt-1 mb-3 text-body leading-[21px] text-[var(--eh-text)]">{view.amberBox.body}</p>}
                {view.amberBox.attachmentLabel && (
                  <span className="mb-3.5 inline-flex items-center gap-1 text-body font-semibold text-[var(--eh-text)]">
                    {view.amberBox.attachmentLabel}
                    <Icon name="chevron-right" className="h-3.5 w-3.5" />
                  </span>
                )}
                <div className="flex gap-2">
                  {view.amberBox.buttons.map((btn) => (
                    <button
                      key={btn.id}
                      type="button"
                      disabled={busy}
                      data-testid={`issue-amber-btn-${btn.id}`}
                      onClick={() => handleAmberButton(btn)}
                      className={cn(
                        "h-11 flex-1 rounded-full px-3 text-body font-semibold transition-opacity disabled:opacity-60",
                        !view.amberBox!.equalWeight && btn.kind === "primary"
                          ? "iss-sun-btn"
                          : "border border-[var(--eh-border)] bg-[var(--eh-card-bg)] text-[var(--eh-text)]",
                      )}
                    >
                      {btn.label}
                    </button>
                  ))}
                </div>
              </div>
            ) : view.sentence ? (
              <p className="mt-2.5 text-section-title leading-[23px] text-[var(--eh-text-muted)]">
                <b className="font-semibold text-[var(--eh-text)]">{view.sentence.bold}</b> {view.sentence.rest}
              </p>
            ) : null}

            {/* Inline editors */}
            {editor?.kind === "ask_changes" && (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  const reason = textInput.trim();
                  if (!reason) return;
                  runMutation(async (c) => {
                    const res = await c.workItems.transitionStage(threadId, { stage: "working", reason });
                    return res.workItem;
                  }, "Sent back to Working").catch(() => undefined);
                }}
                className="mt-3 flex flex-col gap-2 rounded-[14px] border border-[var(--iss-card-border)] p-3"
              >
                <label className="text-caption font-semibold text-[var(--iss-faint)]">What should change?</label>
                <Input
                  value={textInput}
                  onChange={(e) => setTextInput(e.target.value)}
                  placeholder="Describe the changes needed"
                  data-testid="issue-ask-changes-input"
                  autoFocus
                />
                <div className="flex justify-end gap-2">
                  <Button size="sm" variant="ghost" type="button" onClick={() => setEditor(null)}>
                    Cancel
                  </Button>
                  <Button size="sm" variant="primary" type="submit" disabled={!textInput.trim() || busy}>
                    Send back
                  </Button>
                </div>
              </form>
            )}

            {editor?.kind === "add_work" && (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  const title = textInput.trim();
                  if (!title) return;
                  runMutation(async (c) => {
                    await c.createThread({
                      channelId: hostRoomId,
                      parentThreadId: threadId,
                      title,
                    });
                    if (detail?.stage !== "working") {
                      const res = await c.workItems.transitionStage(threadId, { stage: "working", reason: `Added work: ${title}` });
                      return res.workItem;
                    }
                    const refreshed = await c.workItems.getThread(threadId);
                    return refreshed.workItemDetail ?? undefined;
                  }, "Work added").catch(() => undefined);
                }}
                className="mt-3 flex flex-col gap-2 rounded-[14px] border border-[var(--iss-card-border)] p-3"
              >
                <label className="text-caption font-semibold text-[var(--iss-faint)]">What should be added?</label>
                <Input
                  value={textInput}
                  onChange={(e) => setTextInput(e.target.value)}
                  placeholder="New part title"
                  data-testid="issue-add-work-input"
                  autoFocus
                />
                <div className="flex justify-end gap-2">
                  <Button size="sm" variant="ghost" type="button" onClick={() => setEditor(null)}>
                    Cancel
                  </Button>
                  <Button size="sm" variant="primary" type="submit" disabled={!textInput.trim() || busy}>
                    Add part
                  </Button>
                </div>
              </form>
            )}

            {editor?.kind === "assign" && (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  if (!assignAgentId) return;
                  runMutation(async (c) => {
                    const res = await c.workItems.upsertAssignment(threadId, {
                      principalKind: "agent",
                      agentId: assignAgentId,
                      role: assignRole,
                    });
                    return res.workItem;
                  }, "Assignee updated").catch(() => undefined);
                }}
                className="mt-3 flex flex-col gap-2 rounded-[14px] border border-[var(--iss-card-border)] p-3"
              >
                <label className="text-caption font-semibold text-[var(--iss-faint)]">Assign lead or helper</label>
                <div className="flex gap-2">
                  <select
                    value={assignAgentId}
                    onChange={(e) => setAssignAgentId(e.target.value)}
                    aria-label="Agent"
                    className="h-9 flex-1 rounded-[9px] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-2 text-list text-[var(--eh-text)]"
                  >
                    {enabledAgents.map((a) => (
                      <option key={a.id} value={a.id}>
                        {a.name}
                      </option>
                    ))}
                  </select>
                  <select
                    value={assignRole}
                    onChange={(e) => setAssignRole(e.target.value as AssignmentRole)}
                    aria-label="Role"
                    className="h-9 rounded-[9px] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-2 text-list text-[var(--eh-text)]"
                  >
                    <option value="lead">Lead</option>
                    <option value="contributor">Contributor</option>
                    <option value="reviewer">Reviewer</option>
                    <option value="approver">Approver</option>
                  </select>
                </div>
                {view.helpers.length > 0 && (
                  <div className="flex flex-wrap gap-1.5 pt-1">
                    {view.helpers.map((h) => (
                      <button
                        key={h.id}
                        type="button"
                        onClick={() => {
                          runMutation((c) => c.workItems.removeAssignment(threadId, h.id), `Removed ${h.displayName}`).catch(
                            () => undefined,
                          );
                        }}
                        className="inline-flex items-center gap-1 rounded-full border border-[var(--iss-card-border)] px-2 py-0.5 text-micro text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                      >
                        {h.displayName} ({h.role}) ×
                      </button>
                    ))}
                  </div>
                )}
                <div className="flex justify-end gap-2">
                  <Button size="sm" variant="ghost" type="button" onClick={() => setEditor(null)}>
                    Cancel
                  </Button>
                  <Button size="sm" variant="primary" type="submit" disabled={!assignAgentId || busy}>
                    Save
                  </Button>
                </div>
              </form>
            )}

            {editor?.kind === "add_check" && (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  const label = checkLabel.trim();
                  if (!label) return;
                  runMutation(async (c) => {
                    const res = await c.workItems.addCheck(threadId, { kind: checkKind, label, required: true });
                    return res.workItem;
                  }, "Check added").catch(() => undefined);
                }}
                className="mt-3 flex flex-col gap-2 rounded-[14px] border border-[var(--iss-card-border)] p-3"
              >
                <label className="text-caption font-semibold text-[var(--iss-faint)]">Add proof check</label>
                <select
                  value={checkKind}
                  onChange={(e) => setCheckKind(e.target.value as CheckKind)}
                  aria-label="Check kind"
                  className="h-9 rounded-[9px] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-2 text-list text-[var(--eh-text)]"
                >
                  <option value="artifact_attached">Attached report or file</option>
                  <option value="owner_accepted">Your acceptance</option>
                  <option value="custom">Custom check</option>
                </select>
                <Input
                  value={checkLabel}
                  onChange={(e) => setCheckLabel(e.target.value)}
                  placeholder="e.g. Test report"
                  data-testid="issue-add-check-label"
                />
                <div className="flex justify-end gap-2">
                  <Button size="sm" variant="ghost" type="button" onClick={() => setEditor(null)}>
                    Cancel
                  </Button>
                  <Button size="sm" variant="primary" type="submit" disabled={!checkLabel.trim() || busy}>
                    Add
                  </Button>
                </div>
              </form>
            )}

            {editor?.kind === "waive_check" && (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  const waiveReason = textInput.trim();
                  if (!waiveReason) return;
                  runMutation(async (c) => {
                    const res = await c.workItems.updateCheck(editor.targetThreadId, editor.checkId, { status: "waived", waiveReason });
                    return editor.targetThreadId === threadId ? res.workItem : undefined;
                  }, "Check skipped").catch(() => undefined);
                }}
                className="mt-3 flex flex-col gap-2 rounded-[14px] border border-[var(--iss-card-border)] p-3"
              >
                <label className="text-caption font-semibold text-[var(--iss-faint)]">
                  Skip &ldquo;{editor.label}&rdquo; — reason required
                </label>
                <Input value={textInput} onChange={(e) => setTextInput(e.target.value)} placeholder="Why skip this check?" autoFocus />
                <div className="flex justify-end gap-2">
                  <Button size="sm" variant="ghost" type="button" onClick={() => setEditor(null)}>
                    Cancel
                  </Button>
                  <Button size="sm" variant="primary" type="submit" disabled={!textInput.trim() || busy}>
                    Skip check
                  </Button>
                </div>
              </form>
            )}

            {editor?.kind === "add_relation" && (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  const targetNum = Number(relationTarget.replace(/\D/g, ""));
                  if (!Number.isSafeInteger(targetNum) || targetNum <= 0) return;
                  runMutation(async (c) => {
                    const res = await c.workItems.addRelation(threadId, { toThreadId: targetNum, kind: relationKind });
                    return res.workItem;
                  }, "Link saved").catch(() => undefined);
                }}
                className="mt-3 flex flex-col gap-2 rounded-[14px] border border-[var(--iss-card-border)] p-3"
              >
                <label className="text-caption font-semibold text-[var(--iss-faint)]">Link issue</label>
                <select
                  value={relationKind}
                  onChange={(e) => setRelationKind(e.target.value as "depends_on" | "regression_of")}
                  aria-label="Relation kind"
                  className="h-9 rounded-[9px] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-2 text-list text-[var(--eh-text)]"
                >
                  <option value="depends_on">Starts after</option>
                  <option value="regression_of">Regression of</option>
                </select>
                <Input
                  value={relationTarget}
                  onChange={(e) => setRelationTarget(e.target.value)}
                  placeholder="Target thread ID (e.g. 431)"
                />
                <div className="flex justify-end gap-2">
                  <Button size="sm" variant="ghost" type="button" onClick={() => setEditor(null)}>
                    Cancel
                  </Button>
                  <Button size="sm" variant="primary" type="submit" disabled={!relationTarget.trim() || busy}>
                    Save link
                  </Button>
                </div>
              </form>
            )}

            {/* Finish-line parts (strictly connecting ONLY when next part depends on current part) */}
            <div className="mt-[22px]" data-testid="issue-finish-line">
              {view.parts.map((part) => (
                <div
                  key={part.threadId}
                  data-testid={`issue-part-${part.threadId}`}
                  data-connected={part.connectsToNext ?? "none"}
                  className="iss-part-row"
                >
                  <div className="iss-part-rail">
                    <PartNode part={part} />
                    {part.connectsToNext && (
                      <i
                        aria-hidden="true"
                        data-testid={`issue-part-connector-${part.threadId}`}
                        className={cn("iss-connector", part.connectsToNext === "solid_ok" && "iss-connector-ok")}
                      />
                    )}
                  </div>
                  <div className="min-w-0 flex-1 pb-[18px]">
                    <div
                      className={cn(
                        "text-body-lg leading-5 font-medium",
                        part.isCanceled
                          ? "text-[var(--eh-text-muted)] line-through"
                          : part.isMuted
                            ? "text-[var(--eh-text-muted)]"
                            : "text-[var(--eh-text)]",
                      )}
                    >
                      {part.title}
                    </div>
                    <small className="mt-0.5 block text-list leading-[18px] text-[var(--eh-text-muted)]">{part.subtitle}</small>
                    {part.proofRows.map((row) => (
                      <div key={row.id} className="mt-[5px] flex items-center gap-1.5 text-list leading-[18px] text-[var(--eh-text-muted)]">
                        <WorkItemGlyph state={row.glyph} size={14} />
                        <span className="min-w-0 flex-1">{row.label}</span>
                        {row.waivable && row.checkId != null && (
                          <button
                            type="button"
                            data-testid={`issue-waive-check-${part.threadId}-${row.checkId}`}
                            onClick={() => {
                              setTextInput("");
                              setEditor({
                                kind: "waive_check",
                                targetThreadId: part.threadId,
                                checkId: row.checkId!,
                                label: row.label,
                              });
                            }}
                            className="text-caption text-[var(--iss-faint)] hover:text-[var(--eh-text)]"
                          >
                            Skip
                          </button>
                        )}
                      </div>
                    ))}
                  </div>
                </div>
              ))}

              {view.parentProofRows.length > 0 && (
                <div data-testid="issue-parent-proof-rows" className="mb-4 flex flex-col gap-[5px]">
                  {view.parentProofRows.map((row) => (
                    <div key={row.id} className="flex items-center gap-1.5 text-list leading-[18px] text-[var(--eh-text-muted)]">
                      <WorkItemGlyph state={row.glyph} size={14} />
                      <span className="min-w-0 flex-1">{row.label}</span>
                      {row.waivable && row.checkId != null && (
                        <button
                          type="button"
                          data-testid={`issue-waive-check-${threadId}-${row.checkId}`}
                          onClick={() => {
                            setTextInput("");
                            setEditor({
                              kind: "waive_check",
                              targetThreadId: threadId,
                              checkId: row.checkId!,
                              label: row.label,
                            });
                          }}
                          className="text-caption text-[var(--iss-faint)] hover:text-[var(--eh-text)]"
                        >
                          Skip
                        </button>
                      )}
                    </div>
                  ))}
                </div>
              )}

              {view.showRuleBeforeFinish && <i aria-hidden="true" className="iss-rule" />}

              {view.ownerAcceptedRow && (
                <div className="iss-part-row">
                  <div className="iss-part-rail">
                    <WorkItemGlyph state={view.ownerAcceptedRow.glyph} size={22} />
                    <i
                      aria-hidden="true"
                      className={cn("iss-connector", view.ownerAcceptedRow.connectsToFinish === "solid_ok" && "iss-connector-ok")}
                    />
                  </div>
                  <div className="min-w-0 flex-1 pb-[18px]">
                    <div className="text-body-lg leading-5 font-medium text-[var(--eh-text)]">{view.ownerAcceptedRow.label}</div>
                    <small className="mt-0.5 block text-list leading-[18px] text-[var(--eh-text-muted)]">
                      {view.ownerAcceptedRow.subtitle}
                    </small>
                  </div>
                </div>
              )}

              <div className="iss-part-row" data-testid="issue-finish-row">
                <div className="iss-part-rail">
                  <WorkItemGlyph state={view.finishRow.glyph} size={28} />
                </div>
                <div className="min-w-0 flex-1">
                  <div className="text-body-lg leading-5 font-semibold text-[var(--eh-text)]">{view.finishRow.title}</div>
                  <small className="mt-0.5 block text-list leading-[18px] text-[var(--eh-text-muted)]">{view.finishRow.subtitle}</small>
                  {view.finishRow.showCloseByHand && (
                    <button
                      type="button"
                      disabled={busy}
                      data-testid="issue-close-by-hand-btn"
                      onClick={() => {
                        runMutation(async (c) => {
                          const res = await c.workItems.transitionStage(threadId, {
                            stage: "done",
                            manualClose: true,
                            reason: "Closed by hand",
                          });
                          return res.workItem;
                        }, "Closed by hand").catch(() => undefined);
                      }}
                      className="mt-2.5 inline-flex h-9 items-center rounded-full border border-[var(--iss-card-border)] px-3.5 text-list font-semibold text-[var(--eh-text)] hover:border-[var(--eh-border-heavy)] disabled:opacity-60"
                    >
                      Close by hand
                    </button>
                  )}
                </div>
              </div>
            </div>

            {/* Regression chip ONLY (never any build chip at PR 5) */}
            {view.regressionChip && (
              <div className="mt-3">
                <button
                  type="button"
                  data-testid="issue-regression-chip"
                  onClick={() => onSelectThread(view.regressionChip!.targetThreadId)}
                  className="inline-flex h-[26px] items-center gap-1 rounded-full border border-[var(--iss-card-border)] px-2.5 text-caption font-semibold text-[var(--eh-text)] hover:border-[var(--eh-border-heavy)]"
                >
                  {view.regressionChip.label}
                  <Icon name="chevron-right" className="h-3 w-3" />
                </button>
              </div>
            )}

            {view.lastMoveLine && (
              <p data-testid="issue-last-move" className="mt-3 text-caption leading-[17px] text-[var(--iss-faint)]">
                {view.lastMoveLine}
              </p>
            )}
          </>
        )}
      </div>

      {view && (
        <form onSubmit={handleSubmitMessage} className="shrink-0 border-t border-[var(--iss-card-border)] px-4 py-3">
          <div className="flex items-center gap-2 rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] py-1 pr-1 pl-3.5">
            <input
              type="text"
              value={messageText}
              onChange={(e) => setMessageText(e.target.value)}
              placeholder={view.composerPlaceholder}
              aria-label={view.composerPlaceholder}
              className="h-9 min-w-0 flex-1 bg-transparent text-body text-[var(--eh-text)] placeholder:text-[var(--iss-faint)] focus:outline-none"
            />
            <button
              type="submit"
              disabled={!messageText.trim() || busy}
              aria-label="Send message"
              className="iss-sun-btn grid h-9 w-9 shrink-0 place-items-center rounded-full disabled:opacity-40"
            >
              <Icon name="arrow-up" className="h-4 w-4" />
            </button>
          </div>
        </form>
      )}
    </aside>
  );
}
