import { useEffect, useState } from "react";
import type { ActionKind, Approval, ApprovalDecision, ConnectionView, SpaceView } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, Input, cn, Icon } from "@/design-system/index.ts";
import { copyToClipboard, fireAndForget, formatBytes, formatCurrency, formatRelativeTime, shortSha } from "@/features/phase3Data.ts";
import { capabilityGateLabel, isFixedCoreAction, matchActionGroup, matchConnectionForApproval } from "./capabilityGate.ts";

export interface ApprovalDetailPanelProps {
  approval: Approval;
  connections?: readonly ConnectionView[];
  spaces?: readonly SpaceView[];
  notice?: { text: string; failed: boolean } | null;
  submitting?: boolean;
  onDecide: (decision: ApprovalDecision, reason?: string) => Promise<void> | void;
  onWithdraw: (reason?: string) => Promise<void> | void;
  onOpenTask?: (taskId: number) => void;
  onOpenConnection?: (connectionId: string) => void;
  enableKeyboardShortcuts?: boolean;
}

export function actionKindTone(kind: ActionKind): "danger" | "warn" | "accent" | "neutral" {
  switch (kind) {
    case "payment":
    case "credential":
    case "secret":
    case "account_security":
      return "danger";
    case "deploy":
    case "merge":
    case "as_owner":
      return "warn";
    case "post":
    case "send":
    case "create":
      return "accent";
    default:
      return "neutral";
  }
}

export function approvalStateTone(state: string): "success" | "danger" | "warn" | "info" | "neutral" {
  switch (state) {
    case "approved":
    case "used":
      return "success";
    case "rejected":
      return "danger";
    case "expired":
    case "withdrawn":
      return "warn";
    case "pending":
      return "info";
    default:
      return "neutral";
  }
}

/** Verbatim approval inspection surface showing exact payload text, attached SHA-256 digests, amount, and bound Approve/Reject/Withdraw controls. */
export function ApprovalDetailPanel({
  approval,
  connections = [],
  spaces = [],
  notice,
  submitting = false,
  onDecide,
  onWithdraw,
  onOpenTask,
  onOpenConnection,
  enableKeyboardShortcuts = true,
}: ApprovalDetailPanelProps) {
  const fixedCore = isFixedCoreAction(approval.kind);
  const matchedConn = matchConnectionForApproval(approval, connections);
  const matchedGroup = matchedConn ? matchActionGroup(approval, matchedConn) : null;
  const matchedSpaceNames = matchedConn
    ? matchedConn.allSpaces
      ? ["All spaces"]
      : matchedConn.spaces.map((id) => spaces.find((s) => s.id === id)?.name ?? `Space ${id}`)
    : [];
  const [reason, setReason] = useState("");
  const [copiedPayload, setCopiedPayload] = useState(false);
  const [copiedHash, setCopiedHash] = useState(false);
  const [confirmWithdraw, setConfirmWithdraw] = useState(false);

  useEffect(() => {
    setReason("");
    setConfirmWithdraw(false);
  }, [approval.id]);

  const isPending = approval.state === "pending";
  const waitsOnYou = isPending && approval.waitsOnOwner !== false;
  const canWithdraw = approval.state === "pending" || (approval.state === "approved" && !approval.imported);
  const formattedAmount = formatCurrency(approval.amountCents, approval.amountCurrency);

  // Scoped keyboard shortcuts `A` (Approve) and `R` (Reject) while viewing an actionable pending approval
  useEffect(() => {
    if (!enableKeyboardShortcuts || !waitsOnYou || submitting) return undefined;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)) return;
      const lower = e.key.toLowerCase();
      if (lower === "a") {
        e.preventDefault();
        fireAndForget(onDecide("approve", reason.trim() || undefined));
      } else if (lower === "r") {
        e.preventDefault();
        fireAndForget(onDecide("reject", reason.trim() || undefined));
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [enableKeyboardShortcuts, onDecide, reason, submitting, waitsOnYou]);

  const handleCopyText = () => {
    if (!approval.text) return;
    fireAndForget(
      copyToClipboard(approval.text).then((ok) => {
        if (ok) {
          setCopiedPayload(true);
          setTimeout(() => setCopiedPayload(false), 1600);
        }
      }),
    );
  };

  const handleCopyHash = () => {
    fireAndForget(
      copyToClipboard(approval.payloadHash).then((ok) => {
        if (ok) {
          setCopiedHash(true);
          setTimeout(() => setCopiedHash(false), 1600);
        }
      }),
    );
  };

  return (
    <div data-testid={`approval-detail-panel-${approval.id}`} className="flex flex-col gap-4">
      {notice && (
        <div
          role="status"
          className={cn(
            "flex items-center gap-2 rounded-[10px] border px-3.5 py-2.5 text-caption font-medium",
            notice.failed
              ? "border-[var(--eh-danger)]/45 bg-[var(--eh-danger-soft)] text-[var(--eh-danger-text)]"
              : "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]",
          )}
        >
          <Icon name="alert-circle" className="h-4 w-4 shrink-0" aria-hidden="true" />
          <span>{notice.text}</span>
        </div>
      )}

      {/* Summary & Metadata Header Card */}
      <Card elevated>
        <CardBody className="flex flex-col gap-3.5 p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <Badge tone={actionKindTone(approval.kind)}>{approval.kind}</Badge>
              <Badge tone={fixedCore ? "danger" : "neutral"}>{capabilityGateLabel(approval.kind)}</Badge>
              <Badge tone={approvalStateTone(approval.state)} dot={isPending}>
                {approval.state}
              </Badge>
              {waitsOnYou && (
                <Badge tone="danger" icon={<Icon name="shield-alert" className="h-2.5 w-2.5" aria-hidden="true" />}>
                  Only you
                </Badge>
              )}
              <span className="font-mono text-micro text-[var(--eh-text-faint)]">#{approval.id}</span>
            </div>

            {approval.task && onOpenTask && (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => onOpenTask(approval.task!)}
                iconRight={<Icon name="arrow-up-right" className="h-3 w-3" aria-hidden="true" />}
              >
                Task #{approval.task}
              </Button>
            )}
          </div>

          <h2 className="text-chat font-semibold leading-snug tracking-[-0.015em] text-[var(--eh-text)]">{approval.summary}</h2>

          {formattedAmount && (
            <div
              data-testid="approval-amount-banner"
              className="flex items-center gap-2.5 rounded-[10px] border border-[var(--eh-danger)]/40 bg-[var(--eh-danger-soft)]/45 px-3.5 py-2.5"
            >
              <Icon name="credit-card" className="h-4.5 w-4.5 shrink-0 text-[var(--eh-danger)]" aria-hidden="true" />
              <div className="flex items-baseline gap-2">
                <span className="text-caption font-medium uppercase tracking-[0.04em] text-[var(--eh-danger-text)]">
                  Payment authorization
                </span>
                <span className="text-chat font-semibold tabular-nums text-[var(--eh-text)]">{formattedAmount}</span>
              </div>
            </div>
          )}

          <dl className="grid grid-cols-1 gap-x-4 gap-y-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3.5 py-3 text-caption sm:grid-cols-2">
            <div className="flex flex-col gap-0.5">
              <dt className="text-micro font-medium uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Target</dt>
              <dd className="font-mono text-caption font-medium text-[var(--eh-text)] break-all">{approval.target}</dd>
            </div>
            <div className="flex flex-col gap-0.5">
              <dt className="text-micro font-medium uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Requesting agent</dt>
              <dd className="font-medium text-[var(--eh-text)]">{approval.agentName ?? approval.agent}</dd>
            </div>
            <div className="flex flex-col gap-0.5">
              <dt className="text-micro font-medium uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Approver</dt>
              <dd className="text-[var(--eh-text)]">{approval.approverNames?.join(", ") || approval.approverName || approval.approver}</dd>
            </div>
            <div className="flex flex-col gap-0.5">
              <dt className="text-micro font-medium uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Requested / Expiry</dt>
              <dd className="inline-flex items-center gap-1.5 text-[var(--eh-text-muted)]">
                <Icon name="clock" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                <span>
                  {formatRelativeTime(approval.createdAt)}
                  {approval.expiresAt ? ` · expires ${formatRelativeTime(approval.expiresAt)}` : ""}
                </span>
              </dd>
            </div>
          </dl>

          <div
            data-testid="approval-capability-gate"
            className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2.5 text-caption"
          >
            <div className="flex min-w-0 flex-col gap-0.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <Icon
                  name={fixedCore ? "shield-alert" : "shield-check"}
                  className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]"
                  aria-hidden="true"
                />
                <span className="font-medium text-[var(--eh-text)]">{capabilityGateLabel(approval.kind)}</span>
                {matchedConn && <Badge tone="neutral">{matchedConn.label}</Badge>}
                {matchedGroup && <Badge tone="neutral">{matchedGroup.policy}</Badge>}
                {matchedSpaceNames.map((name) => (
                  <Badge key={name} tone="neutral">
                    {name}
                  </Badge>
                ))}
              </div>
              {fixedCore && (
                <p className="text-[var(--eh-text-muted)]">
                  Fixed-core action — always requires explicit confirmation; standing allow is blocked.
                </p>
              )}
            </div>
            {matchedConn && onOpenConnection && (
              <Button size="sm" variant="ghost" onClick={() => onOpenConnection(matchedConn.id)}>
                Inspect connection
              </Button>
            )}
          </div>
        </CardBody>
      </Card>

      {/* Verbatim Payload Block (word-for-word) */}
      {approval.text && (
        <Card>
          <div className="flex items-center justify-between border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/55 px-4 py-2">
            <span className="text-caption font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-muted)]">Exact Payload Text</span>
            <Button
              size="sm"
              variant="ghost"
              onClick={handleCopyText}
              iconLeft={
                copiedPayload ? (
                  <Icon name="check" className="h-3 w-3 text-[var(--eh-success)]" />
                ) : (
                  <Icon name="copy" className="h-3 w-3" />
                )
              }
            >
              {copiedPayload ? "Copied" : "Copy verbatim"}
            </Button>
          </div>
          <pre
            data-testid="approval-verbatim-text"
            className="m-0 max-h-72 overflow-auto bg-[var(--eh-inset-bg)] p-4 whitespace-pre-wrap font-mono text-caption leading-[1.6] text-[var(--eh-text)] select-text"
          >
            {approval.text}
          </pre>
        </Card>
      )}

      {/* Attached Files with Size + SHA-256 Digest */}
      {approval.files && approval.files.length > 0 && (
        <Card>
          <div className="border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/55 px-4 py-2">
            <span className="text-caption font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-muted)]">
              Attached Files ({approval.files.length})
            </span>
          </div>
          <div className="divide-y divide-[var(--eh-border-subtle)]">
            {approval.files.map((file, idx) => (
              <div
                key={`${file.sha256}-${idx}`}
                data-testid={`approval-file-${idx}`}
                className="flex flex-wrap items-center justify-between gap-3 px-4 py-2.5 text-caption"
              >
                <div className="flex min-w-0 items-center gap-2">
                  <Icon name="file-text" className="h-4 w-4 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
                  <span className="truncate font-medium text-[var(--eh-text)]">{file.name}</span>
                  <Badge tone="neutral">{formatBytes(file.size)}</Badge>
                </div>
                <span className="font-mono text-caption text-[var(--eh-text-muted)] select-all" title={file.sha256}>
                  sha256: {shortSha(file.sha256)}
                </span>
              </div>
            ))}
          </div>
        </Card>
      )}

      {/* Cryptographic Hash Verification Footer */}
      <div className="flex items-center justify-between gap-3 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/40 px-3.5 py-2 text-caption">
        <div className="flex min-w-0 flex-1 items-center gap-2 text-[var(--eh-text-muted)]">
          <Icon name="lock" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
          <span className="shrink-0">Bound digest:</span>
          <code className="min-w-0 flex-1 truncate font-mono text-caption text-[var(--eh-text)]">{approval.payloadHash}</code>
        </div>
        <Button
          size="sm"
          variant="ghost"
          className="shrink-0"
          onClick={handleCopyHash}
          iconLeft={
            copiedHash ? <Icon name="check" className="h-3 w-3 text-[var(--eh-success)]" /> : <Icon name="copy" className="h-3 w-3" />
          }
        >
          {copiedHash ? "Copied" : "Copy hash"}
        </Button>
      </div>

      {/* Outcome Banner (Resolved States) */}
      {!isPending && (
        <Card>
          <CardBody className="flex flex-wrap items-center justify-between gap-2 p-3.5 text-caption">
            <div className="flex items-center gap-2">
              <Icon name="badge-check" className="h-4 w-4 text-[var(--eh-success)]" aria-hidden="true" />
              <span className="font-medium text-[var(--eh-text)]">
                Marked <strong className="uppercase">{approval.state}</strong>
                {approval.decidedBy ? ` by ${approval.decidedBy}` : ""}
                {approval.decidedVia ? ` via ${approval.decidedVia}` : ""}
              </span>
            </div>
            {approval.decidedAt && <span className="text-[var(--eh-text-faint)]">{formatRelativeTime(approval.decidedAt)}</span>}
            {approval.stateReason && <p className="w-full text-caption text-[var(--eh-text-muted)]">Reason: {approval.stateReason}</p>}
          </CardBody>
        </Card>
      )}

      {/* Waiting on another approver notice */}
      {isPending && !waitsOnYou && (
        <div className="rounded-[10px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)]/50 px-3.5 py-2.5 text-caption text-[var(--eh-text-muted)]">
          This waits on its designated approver ({approval.approverName ?? approval.approver}), not on you: shown here for audit visibility.
        </div>
      )}

      {/* Action Controls: Approve / Reject / Withdraw */}
      {(waitsOnYou || canWithdraw) && (
        <Card elevated>
          <CardBody className="flex flex-col gap-3 p-4">
            {waitsOnYou && (
              <Input
                inputSize="sm"
                label="Decision note (optional)"
                placeholder="Optional reason or condition recorded in the approval log…"
                value={reason}
                onChange={(e) => setReason(e.target.value)}
                disabled={submitting}
              />
            )}

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                {canWithdraw &&
                  (confirmWithdraw ? (
                    <div className="inline-flex items-center gap-1.5 rounded-full border border-[var(--eh-warn)]/40 bg-[var(--eh-warn-soft)] px-2.5 py-1">
                      <span className="text-caption font-medium text-[var(--eh-warn-text)]">Withdraw authorization?</span>
                      <Button
                        size="sm"
                        variant="danger"
                        disabled={submitting}
                        onClick={() => {
                          setConfirmWithdraw(false);
                          fireAndForget(onWithdraw(reason.trim() || undefined));
                        }}
                      >
                        Confirm withdraw
                      </Button>
                      <Button size="sm" variant="ghost" onClick={() => setConfirmWithdraw(false)}>
                        Cancel
                      </Button>
                    </div>
                  ) : (
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={submitting}
                      iconLeft={<Icon name="undo" className="h-3.5 w-3.5" aria-hidden="true" />}
                      onClick={() => setConfirmWithdraw(true)}
                    >
                      Withdraw
                    </Button>
                  ))}
              </div>

              {waitsOnYou && (
                <div className="flex items-center gap-2">
                  <Button
                    size="md"
                    variant="secondary"
                    shortcut="R"
                    disabled={submitting}
                    iconLeft={<Icon name="x-circle" className="h-3.5 w-3.5 text-[var(--eh-danger)]" aria-hidden="true" />}
                    onClick={() => fireAndForget(onDecide("reject", reason.trim() || undefined))}
                  >
                    Reject
                  </Button>
                  <Button
                    size="md"
                    variant="primary"
                    shortcut="A"
                    loading={submitting}
                    disabled={submitting}
                    iconLeft={<Icon name="check-circle" className="h-3.5 w-3.5" aria-hidden="true" />}
                    onClick={() => fireAndForget(onDecide("approve", reason.trim() || undefined))}
                  >
                    Approve payload
                  </Button>
                </div>
              )}
            </div>
          </CardBody>
        </Card>
      )}
    </div>
  );
}
