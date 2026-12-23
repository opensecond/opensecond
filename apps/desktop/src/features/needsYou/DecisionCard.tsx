import { useEffect, useState, type ReactNode } from "react";
import type {
  Approval,
  ApprovalDecision,
  ConnectionDependents,
  Decision,
  NeedKind,
  RunInfo,
  TaskArtifact,
  TaskMoment,
} from "@/api/types.ts";
import { Badge, Button, Card, CardBody, Chip, Icon, Input, Textarea, cn, type TeammateRole } from "@/design-system/index.ts";
import { XReplyCard } from "@/features/chat/XReplyCard.tsx";
import {
  copyToClipboard,
  fireAndForget,
  formatBytes,
  formatCurrency,
  formatDayLabel,
  formatRelativeTime,
  goalDotVar,
  shortSha,
  todayIsoDay,
} from "@/features/phase3Data.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { HoldToConfirmButton } from "./HoldToConfirmButton.tsx";
import { NeedsYouHeader } from "./NeedsYouHeader.tsx";
import { dayDiffFromToday } from "./needsGrouping.ts";
import { classifyDecisionGate, classifyRiskTier, gateMetadata, type DecisionGate, type RiskTier } from "./needsModel.ts";

export interface DecisionEvidenceData {
  body?: string | null;
  history?: readonly TaskMoment[] | null;
  runs?: readonly RunInfo[] | null;
}

const CAPS_LABEL_CLS = "text-micro font-semibold uppercase tracking-[0.045em] text-[var(--eh-text-faint)]";
const SUB_HEAD_CLS = "text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]";
const SURFACE_BOX_CLS = "flex flex-col gap-2 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-3";
const CONSEQUENCE_CLS =
  "flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-3 py-2 text-caption text-[var(--eh-text-muted)]";
const ACTIONS_ROW_CLS = "flex flex-wrap items-center justify-between gap-2 pt-0.5";
const CHOICE_SELECTED_CLS = "border-[var(--eh-text)] bg-[var(--eh-selected-bg)]";
const CHOICE_IDLE_CLS =
  "border-[var(--eh-border)] bg-[var(--eh-inset-bg)] hover:border-[var(--eh-border-heavy)] hover:bg-[var(--eh-hover)]/45";
// Flat (a task rail): tactile, borderless tonal tiles; the picked one lifts a step and takes a hairline ring and a check.
const TILE_IDLE_CLS = "bg-[var(--eh-hover)] hover:bg-[var(--eh-soft-2)]";
const TILE_SELECTED_CLS = "bg-[var(--eh-soft-2)] shadow-[inset_0_0_0_1px_var(--eh-border-heavy)]";
const TITLE_CLS = "text-body font-semibold leading-snug tracking-[-0.015em] text-[var(--eh-text)]";

function EvidenceSection({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-3">
      <div className={CAPS_LABEL_CLS}>{title}</div>
      {children}
    </div>
  );
}

export interface DecisionCardProps {
  taskId: number;
  cardTestId?: string;
  taskKey?: string;
  title: string;
  projectName?: string | null;
  goalId?: number | null;
  needKind?: NeedKind | null;
  decideBy?: string | null;
  hardBy?: boolean | null;
  asked?: string | null;
  decision: Decision;
  artifacts?: readonly TaskArtifact[] | null;
  submitting?: boolean;
  onSubmitChoice: (choice: string) => Promise<void> | void;
  onMarkXPosted?: (artifactId: number, optionIndex: number) => Promise<void> | void;
  onOpenTask?: () => void;
  onOpenExternal?: (url: string) => void;
  onOpenFile?: (file: { name: string; url: string }) => void;
  compact?: boolean;
  /** Flat, for a task page's rail: no card, no repeated title/key/project, options picked then confirmed. */
  flat?: boolean;
  /* Redesigned 4-Gate + 3-Tier + Progressive Disclosure props */
  gate?: DecisionGate;
  riskTier?: RiskTier;
  tier3Reason?: string | null;
  isBlocking?: boolean;
  agentName?: string;
  agentRole?: TeammateRole;
  approval?: Approval | null;
  evidence?: DecisionEvidenceData | null;
  browserHandoff?: { url?: string | null; control?: string | null; onOpenBrowser?: () => void } | null;
  connectionAuth?: {
    connectionId: string;
    label: string;
    connector: string;
    dependents?: ConnectionDependents;
    reconnecting?: boolean;
    onReconnect: () => Promise<void> | void;
    onSnooze?: () => Promise<void> | void;
    onOpenConnections?: () => void;
  } | null;
  matchedConnection?: {
    id: string;
    label: string;
    connector: string;
    spaceNames: string[];
    fixedCore: boolean;
  } | null;
  selectedChoiceIndex?: number;
  onSelectedChoiceIndexChange?: (index: number) => void;
  onApproveApproval?: (reason?: string) => Promise<void> | void;
  onRejectApproval?: (reason?: string) => Promise<void> | void;
  onRequestTweak?: (note: string) => Promise<void> | void;
  onDeferLater?: () => void;
  onSkip?: () => void;
  onOpenApprovals?: () => void;
  holdNotice?: string | null;
  onHoldEarlyRelease?: (heldMs: number) => void;
}

/** 20-second progressive-disclosure decision card supporting 4 typed gates and 3 risk tiers. */
export function DecisionCard({
  taskId,
  cardTestId,
  taskKey,
  title,
  projectName,
  goalId,
  needKind,
  decideBy,
  hardBy,
  asked,
  decision,
  artifacts,
  submitting = false,
  onSubmitChoice,
  onMarkXPosted,
  onOpenTask,
  onOpenExternal,
  onOpenFile,
  compact = false,
  flat = false,
  gate: gateOverride,
  riskTier: riskTierOverride,
  tier3Reason: tier3ReasonOverride,
  isBlocking = false,
  agentName = "Ember",
  agentRole = "lead",
  approval = null,
  evidence = null,
  browserHandoff = null,
  connectionAuth = null,
  matchedConnection = null,
  selectedChoiceIndex: controlledChoiceIdx,
  onSelectedChoiceIndexChange,
  onApproveApproval,
  onRejectApproval,
  onRequestTweak,
  onDeferLater,
  onSkip,
  onOpenApprovals,
  holdNotice = null,
  onHoldEarlyRelease,
}: DecisionCardProps) {
  const defaultChoiceIdx = typeof decision.recommend === "number" && decision.recommend >= 0 ? decision.recommend : 0;
  const [uncontrolledChoiceIdx, setUncontrolledChoiceIdx] = useState<number>(defaultChoiceIdx);
  const selectedChoiceIdx = controlledChoiceIdx ?? uncontrolledChoiceIdx;
  const setSelectedChoiceIdx = (idx: number) => {
    setUncontrolledChoiceIdx(idx);
    onSelectedChoiceIndexChange?.(idx);
  };

  const [draftText, setDraftText] = useState<string>(decision.draft ?? "");
  const [editingDraft, setEditingDraft] = useState<boolean>(!onDeferLater && typeof decision.draft === "string");
  const [copiedDraft, setCopiedDraft] = useState(false);
  const [copiedHash, setCopiedHash] = useState(false);
  const [evidenceOpen, setEvidenceOpen] = useState(false);
  const [tweakOpen, setTweakOpen] = useState(false);
  const [tweakText, setTweakText] = useState("");
  const [tweakSent, setTweakSent] = useState<string | null>(null);
  const [localHoldWarning, setLocalHoldWarning] = useState<string | null>(null);

  const itemKey = approval ? `approval-${approval.id}` : `task-${taskId}`;

  useEffect(() => {
    setDraftText(decision.draft ?? "");
    setEditingDraft(!onDeferLater && typeof decision.draft === "string");
    setEvidenceOpen(false);
    setTweakOpen(false);
    setTweakText("");
    setTweakSent(null);
    setLocalHoldWarning(null);
  }, [decision.draft, itemKey, onDeferLater]);

  useEffect(() => {
    setUncontrolledChoiceIdx(typeof decision.recommend === "number" && decision.recommend >= 0 ? decision.recommend : 0);
  }, [decision.recommend, itemKey]);

  const resolvedGate: DecisionGate =
    gateOverride ??
    classifyDecisionGate({
      source: approval ? "approval" : "task",
      needKind: decision.kind ?? needKind,
      decision,
      approval,
      title,
    });

  const derivedTier = classifyRiskTier({
    source: approval ? "approval" : "task",
    gate: resolvedGate,
    approval,
    title,
    decision,
  });
  const riskTier: RiskTier = riskTierOverride ?? derivedTier.tier;
  const tier3Reason = tier3ReasonOverride ?? derivedTier.reason;
  const isTier3 = riskTier === 3;

  const gateInfo = gateMetadata(resolvedGate);
  const today = todayIsoDay();
  const dayDelta = dayDiffFromToday(decideBy, today);
  const overdue = dayDelta !== null && dayDelta < 0;
  const dueToday = dayDelta === 0;
  const dueTone = overdue || (dueToday && hardBy) ? "danger" : dueToday ? "warn" : "neutral";
  const dayLabel = formatDayLabel(decideBy, today);

  const structuredChoices = decision.choices ?? [];
  const decisionOptions = decision.options ?? [];
  const hasStructured = structuredChoices.length > 0;
  const artifactById = new Map((artifacts ?? []).map((a) => [a.id, a]));
  const nonXArtifacts = (artifacts ?? []).filter((a) => !a.x);
  const xArtifacts = (artifacts ?? []).filter((a) => Boolean(a.x));

  const formattedAmount = approval ? formatCurrency(approval.amountCents, approval.amountCurrency) : null;
  const evidenceCount =
    (evidence?.body ? 1 : 0) +
    (evidence?.history?.length ?? 0) +
    (evidence?.runs?.length ?? 0) +
    (approval?.files?.length ?? 0) +
    nonXArtifacts.length +
    (approval?.payloadHash ? 1 : 0);

  const displayHoldWarning = holdNotice ?? localHoldWarning;

  const openArtifact = (art: TaskArtifact) => {
    if (!art.url) return;
    const isExternalWeb = /^https?:\/\//i.test(art.url) && !art.url.includes("/uploads/");
    if (!isExternalWeb && onOpenFile) onOpenFile({ name: art.name, url: art.url });
    else if (onOpenExternal) onOpenExternal(art.url);
  };

  const handleCopyText = (text: string, setFlag: (v: boolean) => void) => {
    fireAndForget(
      copyToClipboard(text).then((ok) => {
        if (ok) {
          setFlag(true);
          setTimeout(() => setFlag(false), 1600);
        }
      }),
    );
  };

  const handleCopyDraft = () => handleCopyText(draftText, setCopiedDraft);

  const handleCopyHash = () => {
    if (approval?.payloadHash) handleCopyText(approval.payloadHash, setCopiedHash);
  };

  const handleEarlyRelease = (heldMs: number) => {
    const secs = (heldMs / 1000).toFixed(1);
    setLocalHoldWarning(`Held ${secs}s — hold for 1.2s to confirm. Single clicks are blocked on Tier 3 actions.`);
    onHoldEarlyRelease?.(heldMs);
  };

  const handlePrimaryConfirm = () => {
    if (isTier3) return;
    if (approval && onApproveApproval) {
      fireAndForget(onApproveApproval());
      return;
    }
    if (typeof decision.draft === "string" && draftText.trim()) {
      fireAndForget(onSubmitChoice(draftText.trim()));
      return;
    }
    if (hasStructured) {
      const picked = structuredChoices[selectedChoiceIdx] ?? structuredChoices[0];
      const value = decisionOptions[selectedChoiceIdx] ?? picked?.title ?? picked?.label ?? "";
      if (value) fireAndForget(onSubmitChoice(value));
      return;
    }
    const pickedOpt = decisionOptions[selectedChoiceIdx] ?? decisionOptions[0];
    if (pickedOpt) fireAndForget(onSubmitChoice(pickedOpt));
  };

  const handleRejectOrHold = () => {
    if (approval && onRejectApproval) {
      fireAndForget(onRejectApproval());
      return;
    }
    if (onSkip) {
      onSkip();
      return;
    }
    const fallbackReject = decisionOptions[1] ?? "Hold";
    fireAndForget(onSubmitChoice(fallbackReject));
  };

  const renderConfirmBtn = (label: string, onClick: () => void, shortcut?: string, extraCls?: string) => (
    <Button
      size="sm"
      variant="yes"
      shortcut={shortcut}
      loading={submitting}
      disabled={submitting}
      iconLeft={<Icon name="check" className="h-3.5 w-3.5" aria-hidden="true" />}
      onClick={onClick}
      className={extraCls}
    >
      {label}
    </Button>
  );

  const renderTriageLeftActions = (rejectOnTier3 = false) => {
    if (!onDeferLater && !onSkip && !(approval && onRejectApproval)) return null;
    return (
      <div className="flex flex-wrap items-center gap-1.5">
        {onDeferLater && (
          <Button size="sm" variant="ghost" shortcut="L" disabled={submitting} onClick={onDeferLater}>
            Later
          </Button>
        )}
        {rejectOnTier3 && approval && onRejectApproval ? (
          <Button
            size="sm"
            variant="secondary"
            disabled={submitting}
            onClick={() => fireAndForget(onRejectApproval())}
            iconLeft={<Icon name="x-circle" className="h-3.5 w-3.5 text-[var(--eh-danger)]" aria-hidden="true" />}
          >
            Reject
          </Button>
        ) : (
          onSkip && (
            <Button size="sm" variant="ghost" shortcut="S" disabled={submitting} onClick={onSkip}>
              Skip
            </Button>
          )
        )}
      </div>
    );
  };

  const renderTier3ImpactAndHold = () => {
    const primaryHoldLabel = formattedAmount ? `Hold to confirm (${formattedAmount})` : "Hold to confirm";
    const rows: Array<{ k: string; v: string; mono?: boolean; danger?: boolean }> = approval
      ? [
          ...(formattedAmount ? [{ k: "Amount", v: formattedAmount, danger: true }] : []),
          { k: "Target", v: approval.target, mono: true },
          { k: "Agent", v: approval.agentName ?? approval.agent },
          { k: "Bound digest", v: shortSha(approval.payloadHash), mono: true },
        ]
      : [
          { k: "Action", v: title },
          ...(projectName ? [{ k: "Project", v: projectName }] : []),
          { k: "Reversibility", v: tier3Reason ?? "Irreversible or financial commitment", danger: true },
        ];

    return (
      <div className="flex flex-col gap-3">
        <div className="overflow-hidden rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)]">
          {rows.map((r) => (
            <div
              key={r.k}
              className="flex items-baseline justify-between gap-3 border-b border-[var(--eh-border-subtle)] px-3 py-2 text-caption last:border-b-0"
            >
              <span className="shrink-0 text-caption text-[var(--eh-text-faint)]">{r.k}</span>
              <span
                className={cn(
                  "truncate text-right font-medium",
                  r.mono && "font-mono text-caption",
                  r.danger ? "font-semibold text-[var(--eh-danger-text)] tabular-nums" : "text-[var(--eh-text)]",
                )}
              >
                {r.v}
              </span>
            </div>
          ))}
        </div>

        {approval?.text && (
          <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-3 py-2 text-caption leading-relaxed text-[var(--eh-text-muted)]">
            {approval.text}
          </div>
        )}

        <div className={ACTIONS_ROW_CLS}>
          {renderTriageLeftActions(true)}
          <div className="ml-auto flex items-center gap-2">
            {!approval && decisionOptions[1] && (
              <Button size="sm" variant="secondary" disabled={submitting} onClick={handleRejectOrHold}>
                {decisionOptions[1]}
              </Button>
            )}
            <HoldToConfirmButton
              label={primaryHoldLabel}
              disabled={submitting}
              loading={submitting}
              onEarlyRelease={handleEarlyRelease}
              onConfirm={() => {
                setLocalHoldWarning(null);
                if (approval && onApproveApproval) return onApproveApproval();
                return onSubmitChoice(decisionOptions[0] ?? "Confirm");
              }}
            />
          </div>
        </div>
      </div>
    );
  };

  const renderApproveBody = () => {
    const hasDraft = typeof decision.draft === "string";
    const outboundText = approval?.text ?? draftText;
    const primaryLabel = approval
      ? approval.kind === "send" || approval.kind === "post"
        ? "Send it"
        : "Approve payload"
      : (decisionOptions[0] ?? (hasDraft ? "Send it" : "Approve"));

    return (
      <div className="flex flex-col gap-2.5">
        {/* Outbound Preview / Editable Draft */}
        {(hasDraft || approval?.text) && (
          <div className={SURFACE_BOX_CLS}>
            <div className="flex items-center justify-between gap-2">
              <span className={SUB_HEAD_CLS}>Exact outbound preview</span>
              <div className="flex items-center gap-1.5">
                {approval?.target && <span className="truncate font-mono text-micro text-[var(--eh-text-muted)]">{approval.target}</span>}
                {hasDraft && draftText !== decision.draft && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => setDraftText(decision.draft ?? "")}
                    iconLeft={<Icon name="rotate-ccw" className="h-3 w-3" aria-hidden="true" />}
                  >
                    Reset
                  </Button>
                )}
                {outboundText && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      if (hasDraft) handleCopyDraft();
                      else fireAndForget(copyToClipboard(outboundText));
                    }}
                    iconLeft={
                      copiedDraft ? (
                        <Icon name="check" className="h-3 w-3 text-[var(--eh-success)]" />
                      ) : (
                        <Icon name="copy" className="h-3 w-3" />
                      )
                    }
                  >
                    {copiedDraft ? "Copied" : "Copy"}
                  </Button>
                )}
              </div>
            </div>

            {hasDraft && editingDraft ? (
              <Textarea
                aria-label={`Draft reply for ${title}`}
                value={draftText}
                onChange={(e) => setDraftText(e.target.value)}
                rows={3}
                maxRows={8}
                disabled={submitting}
              />
            ) : (
              <div className="self-end w-full rounded-[10px] rounded-br-[3px] border border-[var(--eh-text)]/25 bg-[var(--eh-selected-bg)]/45 px-3 py-2.5 text-caption leading-relaxed whitespace-pre-wrap text-[var(--eh-text)]">
                <div className="mb-1 text-micro font-semibold text-[var(--eh-text-faint)]">
                  {approval ? `${approval.agentName ?? approval.agent} → ${approval.target}` : `Drafted by ${agentName}`}
                </div>
                {outboundText}
              </div>
            )}
          </div>
        )}

        {/* Consequence line */}
        <div className={CONSEQUENCE_CLS}>
          <Icon name="clock" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
          <span className="truncate">
            {approval
              ? `Executes ${approval.kind} against ${approval.target}${approval.expiresAt ? ` · expires ${formatRelativeTime(approval.expiresAt)}` : ""}`
              : (decision.notes?.[0] ?? decision.context ?? "Executes immediately on confirmation")}
          </span>
        </div>

        {/* Actions */}
        <div className={ACTIONS_ROW_CLS}>
          {renderTriageLeftActions(false)}
          <div className="ml-auto flex flex-wrap items-center gap-2">
            {hasDraft && onDeferLater && (
              <Button
                size="sm"
                variant="secondary"
                disabled={submitting}
                iconLeft={<Icon name="edit" className="h-3 w-3" aria-hidden="true" />}
                onClick={() => setEditingDraft((prev) => !prev)}
              >
                {editingDraft ? "Preview" : "Edit"}
              </Button>
            )}
            {!onDeferLater &&
              decisionOptions.slice(1).map((opt) => (
                <Button key={opt} size="sm" variant="secondary" disabled={submitting} onClick={() => fireAndForget(onSubmitChoice(opt))}>
                  {opt}
                </Button>
              ))}
            {approval && onRejectApproval && onDeferLater && (
              <Button size="sm" variant="secondary" disabled={submitting} onClick={() => fireAndForget(onRejectApproval())}>
                Reject
              </Button>
            )}
            <Button
              size="sm"
              variant="yes"
              shortcut={onDeferLater ? "A" : undefined}
              loading={submitting}
              disabled={submitting || (hasDraft && !draftText.trim())}
              iconLeft={<Icon name={hasDraft || approval?.kind === "send" ? "send" : "check"} className="h-3.5 w-3.5" aria-hidden="true" />}
              onClick={handlePrimaryConfirm}
            >
              {hasDraft && editingDraft && !onDeferLater ? "Send edited draft" : primaryLabel}
            </Button>
          </div>
        </div>
      </div>
    );
  };

  const renderChooseBody = () => {
    if (hasStructured) {
      const picked = structuredChoices[selectedChoiceIdx] ?? structuredChoices[0];
      const gridCols = flat
        ? "grid-cols-1"
        : structuredChoices.length >= 3
          ? "grid-cols-1 sm:grid-cols-2 lg:grid-cols-3"
          : structuredChoices.length === 2
            ? "grid-cols-1 sm:grid-cols-2"
            : "grid-cols-1";

      return (
        <div className="flex flex-col gap-3">
          <div className={cn("grid gap-2.5", gridCols)}>
            {structuredChoices.map((choice, idx) => {
              const isRecommended = decision.recommend === idx;
              const isSelected = selectedChoiceIdx === idx;
              const optionValue = decisionOptions[idx] ?? choice.title ?? choice.label;
              const mediaItems = (choice.media ?? [])
                .map((id) => artifactById.get(id))
                .filter((item): item is TaskArtifact => Boolean(item));

              return (
                <div
                  key={`${itemKey}-choice-${idx}`}
                  role="group"
                  aria-label={choice.title ?? choice.label}
                  onClick={() => setSelectedChoiceIdx(idx)}
                  aria-selected={flat ? isSelected : undefined}
                  className={cn(
                    "flex cursor-pointer flex-col justify-between gap-2.5 text-left transition-[border-color,background-color,box-shadow] duration-120",
                    flat
                      ? cn("rounded-[var(--eh-radius-md)] px-3 py-2.5", isSelected ? TILE_SELECTED_CLS : TILE_IDLE_CLS)
                      : cn(
                          "rounded-[10px] border p-3",
                          isSelected ? cn(CHOICE_SELECTED_CLS, "shadow-[var(--eh-shadow-sm)]") : CHOICE_IDLE_CLS,
                        ),
                  )}
                >
                  <div className="flex flex-col gap-2">
                    <div className="flex flex-wrap items-center justify-between gap-1.5">
                      <span className={cn(SUB_HEAD_CLS, "inline-flex items-center gap-1.5 text-[var(--eh-text-muted)]")}>
                        {isSelected && !flat && (
                          <Icon name="check-circle" className="h-3.5 w-3.5 text-[var(--eh-text)]" aria-hidden="true" />
                        )}
                        <span>{choice.label}</span>
                      </span>
                      <div className="flex flex-wrap items-center gap-1">
                        {isRecommended && (
                          <Badge tone="accent" icon={<Icon name="sparkles" className="h-2.5 w-2.5" aria-hidden="true" />}>
                            Recommended
                          </Badge>
                        )}
                        {choice.badge && <Badge tone="neutral">{choice.badge}</Badge>}
                        {flat && isSelected && <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-text)]" aria-hidden="true" />}
                      </div>
                    </div>

                    {choice.title && <div className="text-list font-semibold leading-snug text-[var(--eh-text)]">{choice.title}</div>}
                    {choice.summary && <p className="text-caption leading-relaxed text-[var(--eh-text-muted)]">{choice.summary}</p>}

                    {choice.fields && choice.fields.length > 0 && (
                      <dl
                        className={cn(
                          "grid grid-cols-1 gap-1 text-caption",
                          !flat &&
                            "rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-2.5 py-2",
                        )}
                      >
                        {choice.fields.slice(0, 4).map((field, fIdx) => (
                          <div key={`${itemKey}-c-${idx}-f-${fIdx}`} className="flex items-baseline justify-between gap-2">
                            <dt className="shrink-0 text-[var(--eh-text-faint)]">{field.k}</dt>
                            <dd className="truncate font-mono text-micro font-medium text-[var(--eh-text)]">{field.v}</dd>
                          </div>
                        ))}
                      </dl>
                    )}

                    {[
                      ["Why", choice.why],
                      ["Then", choice.then],
                    ].map(
                      ([k, v]) =>
                        v && (
                          <div key={k} className="text-caption leading-snug text-[var(--eh-text-muted)]">
                            <span className="font-semibold text-[var(--eh-text)]">{k}: </span>
                            {v}
                          </div>
                        ),
                    )}

                    {mediaItems.length > 0 && (
                      <div className="flex flex-wrap gap-1 pt-0.5">
                        {mediaItems.map((media) => (
                          <Chip
                            key={media.id}
                            label={media.name}
                            leading={<Icon name="file-text" className="h-3 w-3" aria-hidden="true" />}
                            onClick={() => openArtifact(media)}
                          />
                        ))}
                      </div>
                    )}
                  </div>

                  {!onDeferLater && !flat && (
                    <Button
                      size="sm"
                      variant={isSelected ? "primary" : "secondary"}
                      loading={submitting && isSelected}
                      disabled={submitting}
                      onClick={(e) => {
                        e.stopPropagation();
                        setSelectedChoiceIdx(idx);
                        fireAndForget(onSubmitChoice(optionValue));
                      }}
                    >
                      {isSelected ? `Confirm · ${choice.title ?? choice.label}` : `Pick ${choice.label}`}
                    </Button>
                  )}
                </div>
              );
            })}
          </div>

          {(onDeferLater || flat) && picked && (
            <div className={ACTIONS_ROW_CLS}>
              {renderTriageLeftActions(false)}
              {renderConfirmBtn(
                `Confirm · ${picked.title ?? picked.label}`,
                handlePrimaryConfirm,
                onDeferLater ? "A" : undefined,
                flat ? "w-full" : "ml-auto",
              )}
            </div>
          )}
        </div>
      );
    }

    const selectedOpt = decisionOptions[selectedChoiceIdx] ?? decisionOptions[0] ?? "Confirm";
    return (
      <div className="flex flex-col gap-3">
        {decisionOptions.length > 0 && (
          <div className={cn("grid grid-cols-1", flat ? "gap-1" : "gap-2 sm:grid-cols-2")}>
            {decisionOptions.map((option, idx) => {
              const isRecommended = decision.recommend === idx;
              const isSelected = selectedChoiceIdx === idx;
              const note = decision.notes?.[idx];
              return (
                <button
                  key={`${itemKey}-opt-${idx}`}
                  type="button"
                  aria-pressed={isSelected}
                  onClick={() => {
                    setSelectedChoiceIdx(idx);
                    if (!onDeferLater && !flat) {
                      fireAndForget(onSubmitChoice(option));
                    }
                  }}
                  className={cn(
                    "flex flex-col text-left transition-[border-color,background-color,box-shadow] duration-120",
                    flat
                      ? cn("gap-0.5 rounded-[var(--eh-radius-md)] px-3 py-2.5", isSelected ? TILE_SELECTED_CLS : TILE_IDLE_CLS)
                      : cn("gap-1.5 rounded-[10px] border p-3", isSelected ? CHOICE_SELECTED_CLS : CHOICE_IDLE_CLS),
                  )}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span
                      className={cn(
                        "inline-flex min-w-0 items-baseline gap-1.5 text-list text-[var(--eh-text)]",
                        flat ? "font-medium" : "font-semibold",
                      )}
                    >
                      {!flat && isSelected && (
                        <Icon name="check-circle" className="h-3.5 w-3.5 shrink-0 self-center text-[var(--eh-text)]" aria-hidden="true" />
                      )}
                      <span>{option}</span>
                      {flat && isRecommended && (
                        <span className="shrink-0 text-caption font-normal text-[var(--eh-text-faint)]">· Suggested</span>
                      )}
                    </span>
                    {flat ? (
                      <Icon
                        name="check"
                        className={cn("h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]", !isSelected && "opacity-0")}
                        aria-hidden="true"
                      />
                    ) : (
                      isRecommended && (
                        <Badge tone="accent" icon={<Icon name="sparkles" className="h-2.5 w-2.5" aria-hidden="true" />}>
                          Recommended
                        </Badge>
                      )
                    )}
                  </div>
                  {note && <span className="text-caption leading-snug text-[var(--eh-text-muted)]">{note}</span>}
                </button>
              );
            })}
          </div>
        )}

        <div className={ACTIONS_ROW_CLS}>
          {renderTriageLeftActions(false)}
          {decisionOptions.length > 0 &&
            renderConfirmBtn(
              `Confirm · ${selectedOpt}`,
              () => fireAndForget(onSubmitChoice(selectedOpt)),
              onDeferLater ? "A" : undefined,
              flat ? "w-full" : "ml-auto",
            )}
        </div>
      </div>
    );
  };

  const renderHandoffBody = () => {
    const stagedSteps = decision.brief && decision.brief.length > 0 ? decision.brief : decision.context ? [decision.context] : [];
    const primaryLabel = decisionOptions[0] ?? `Confirm & resume ${agentName}`;

    return (
      <div className="flex flex-col gap-3">
        <div className={cn(SURFACE_BOX_CLS, "gap-2.5")}>
          <div className="flex items-center justify-between gap-2">
            <span className={SUB_HEAD_CLS}>What {agentName} already staged</span>
            {browserHandoff?.url && <span className="truncate font-mono text-micro text-[var(--eh-text-muted)]">{browserHandoff.url}</span>}
          </div>

          {stagedSteps.length > 0 && (
            <ul className="flex flex-col gap-1.5">
              {stagedSteps.map((step, idx) => (
                <li key={`${itemKey}-staged-${idx}`} className="flex items-start gap-2 text-caption text-[var(--eh-text)]">
                  <Icon name="check-circle" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--eh-success)]" aria-hidden="true" />
                  <span>{step}</span>
                </li>
              ))}
            </ul>
          )}

          <div className={CONSEQUENCE_CLS}>
            <Icon name="lock" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
            <span>Only you can complete this step — {agentName} pauses cleanly until you hand control back.</span>
          </div>
        </div>

        <div className={ACTIONS_ROW_CLS}>
          {renderTriageLeftActions(false)}
          <div className="ml-auto flex flex-wrap items-center gap-2">
            {browserHandoff?.onOpenBrowser && (
              <Button
                size="sm"
                variant="secondary"
                disabled={submitting}
                iconRight={<Icon name="arrow-up-right" className="h-3.5 w-3.5" aria-hidden="true" />}
                onClick={browserHandoff.onOpenBrowser}
              >
                Open live browser
              </Button>
            )}
            {decisionOptions.slice(1).map((opt) => (
              <Button key={opt} size="sm" variant="secondary" disabled={submitting} onClick={() => fireAndForget(onSubmitChoice(opt))}>
                {opt}
              </Button>
            ))}
            {renderConfirmBtn(primaryLabel, handlePrimaryConfirm, onDeferLater ? "A" : undefined)}
          </div>
        </div>
      </div>
    );
  };

  const renderVerifyBody = () => {
    const previewBody = approval?.text ?? decision.draft ?? decision.context ?? "";
    const fileCount = (approval?.files?.length ?? 0) + nonXArtifacts.length;
    const primaryLabel = approval ? "Approve & verify" : (decisionOptions[0] ?? "Verify & approve");

    return (
      <div className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-success)]/30 bg-[var(--eh-success-soft)]/60 px-3 py-2">
          <Badge tone="success" icon={<Icon name="shield-check" className="h-3 w-3" aria-hidden="true" />}>
            Ready for verification
          </Badge>
          <div className="flex flex-wrap items-center gap-3 text-caption text-[var(--eh-success-text)]">
            {fileCount > 0 && (
              <span>
                {fileCount} attached {fileCount === 1 ? "artifact" : "artifacts"}
              </span>
            )}
            {approval?.payloadHash && <span className="font-mono">sha256: {shortSha(approval.payloadHash)}</span>}
            {!approval && <span>{decisionOptions.length > 0 ? decisionOptions.join(" · ") : "Review changes"}</span>}
          </div>
        </div>

        {previewBody && (
          <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-3 text-caption leading-relaxed whitespace-pre-wrap text-[var(--eh-text)]">
            {previewBody}
          </div>
        )}

        {tweakOpen && (
          <div className="flex items-center gap-2">
            <Input
              inputSize="sm"
              aria-label={`Tweak request for ${title}`}
              placeholder={`Tell ${agentName} what to adjust…`}
              value={tweakText}
              onChange={(e) => setTweakText(e.target.value)}
            />
            <Button
              size="sm"
              variant="primary"
              disabled={!tweakText.trim() || submitting}
              onClick={() => {
                const trimmed = tweakText.trim();
                if (!trimmed) return;
                if (onRequestTweak) {
                  fireAndForget(onRequestTweak(trimmed));
                } else {
                  fireAndForget(onSubmitChoice(trimmed));
                }
                setTweakSent(trimmed);
                setTweakOpen(false);
                setTweakText("");
              }}
            >
              Send tweak
            </Button>
          </div>
        )}

        {tweakSent && (
          <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-text)]/35 bg-[var(--eh-selected-bg)]/50 px-3 py-2 text-caption text-[var(--eh-text)]">
            <Icon name="sparkles" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
            <span>
              Sent revision note to {agentName}: “{tweakSent}”
            </span>
          </div>
        )}

        <div className={ACTIONS_ROW_CLS}>
          {renderTriageLeftActions(false)}
          <div className="ml-auto flex flex-wrap items-center gap-2">
            {onRequestTweak && (
              <Button
                size="sm"
                variant="secondary"
                disabled={submitting}
                iconLeft={<Icon name="edit" className="h-3 w-3" aria-hidden="true" />}
                onClick={() => setTweakOpen((prev) => !prev)}
              >
                Request tweak
              </Button>
            )}
            {approval && onRejectApproval && (
              <Button size="sm" variant="secondary" disabled={submitting} onClick={() => fireAndForget(onRejectApproval())}>
                Reject
              </Button>
            )}
            {renderConfirmBtn(primaryLabel, handlePrimaryConfirm, onDeferLater ? "A" : undefined)}
          </div>
        </div>
      </div>
    );
  };

  const gateBody = isTier3
    ? renderTier3ImpactAndHold()
    : resolvedGate === "choose"
      ? renderChooseBody()
      : resolvedGate === "handoff"
        ? renderHandoffBody()
        : resolvedGate === "verify"
          ? renderVerifyBody()
          : renderApproveBody();

  const holdWarning = displayHoldWarning && (
    <div
      role="alert"
      data-testid="tier3-hold-warning"
      className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-danger)]/40 bg-[var(--eh-danger-soft)] px-3 py-2 text-caption font-medium text-[var(--eh-danger-text)]"
    >
      <Icon name="shield-alert" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <span>{displayHoldWarning}</span>
    </div>
  );

  const xCards = xArtifacts.map((art) => (
    <XReplyCard
      key={`x-card-${art.id}`}
      artifact={art}
      compact={compact || flat}
      onOpenExternal={(url) => {
        if (onOpenExternal) onOpenExternal(url);
        else
          getDesktopBridge()
            .shell.openExternal(url)
            .catch(() => undefined);
      }}
      onMarkPosted={onMarkXPosted}
    />
  ));

  if (flat) {
    return (
      <section data-testid={cardTestId ?? `decision-card-${taskId}`} data-flat="true" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-1.5 text-caption">
          <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]" />
          <span className="font-semibold text-[var(--eh-text)]">{isTier3 ? "Needs you · high stakes" : "Needs you"}</span>
          {dayLabel && (
            <span className={cn(dueTone === "neutral" ? "text-[var(--eh-text-faint)]" : "font-medium text-[var(--eh-danger-text)]")}>
              · {hardBy ? `${dayLabel}, hard` : dayLabel}
            </span>
          )}
        </div>
        <p className="text-body font-semibold leading-snug text-[var(--eh-text)]">{decision.question}</p>
        {decision.context && <p className="-mt-1.5 text-caption leading-relaxed text-[var(--eh-text-muted)]">{decision.context}</p>}
        {resolvedGate !== "handoff" && decision.brief && decision.brief.length > 0 && (
          <ul className="flex list-disc flex-col gap-1 pl-4 text-caption leading-relaxed text-[var(--eh-text-muted)]">
            {decision.brief.map((bullet, idx) => (
              <li key={`${itemKey}-brief-${idx}`}>{bullet}</li>
            ))}
          </ul>
        )}
        {gateBody}
        {holdWarning}
        {xCards}
        <div className="flex items-center justify-between gap-2 text-caption text-[var(--eh-text-faint)]">
          <span>Or reply in the conversation</span>
          {(asked ?? decision.asked) && <span>Asked {formatRelativeTime(asked ?? decision.asked)}</span>}
        </div>
      </section>
    );
  }

  return (
    <Card
      elevated
      data-testid={cardTestId ?? `decision-card-${taskId}`}
      className={cn(
        "overflow-hidden transition-[border-color,box-shadow] duration-150",
        isTier3 ? "border-[var(--eh-danger)]/55 shadow-[0_0_0_1px_var(--eh-danger-soft)]" : overdue && "border-[var(--eh-danger)]/45",
      )}
    >
      {/* Tier 3 Warning Header */}
      {isTier3 && (
        <div
          data-testid="tier3-banner"
          className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--eh-danger)]/25 bg-[var(--eh-danger-soft)] px-4 py-2 text-caption font-semibold text-[var(--eh-danger-text)]"
        >
          <span className="inline-flex items-center gap-1.5">
            <Icon name="shield-alert" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>Tier 3 · High-Stakes / Irreversible{tier3Reason ? ` · ${tier3Reason}` : ""}</span>
          </span>
          <Badge tone="danger">No batch approve</Badge>
        </div>
      )}

      <CardBody className={cn("flex flex-col gap-3", compact ? "p-3.5" : "p-4.5")}>
        {/* Unified Needs You header */}
        <NeedsYouHeader
          agentName={approval?.agentName ?? agentName}
          role={agentRole}
          context={isBlocking ? `Blocks ${agentName}` : projectName}
          askedAt={asked ?? decision.asked ?? approval?.createdAt ?? null}
        />

        {/* Card header metadata */}
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="flex min-w-0 flex-1 flex-col gap-1.5">
            <div className="flex flex-wrap items-center gap-1.5">
              {isBlocking && (
                <Badge tone="warn" dot>
                  Blocking {agentName}
                </Badge>
              )}
              <Badge tone={gateInfo.tone}>{gateInfo.full}</Badge>
              {approval && (
                <Badge tone={matchedConnection?.fixedCore ? "danger" : "neutral"}>
                  {matchedConnection?.fixedCore ? "Fixed-core gate" : "Capability gate"}
                </Badge>
              )}
              {matchedConnection && <Badge tone="neutral">{matchedConnection.label}</Badge>}
              {(taskKey || approval) && (
                <span className="font-mono text-micro font-medium text-[var(--eh-text-faint)]">
                  {taskKey ?? (approval ? `#${approval.id}` : "")}
                </span>
              )}
              {projectName && (
                <span className="inline-flex items-center gap-1.5 text-caption font-medium text-[var(--eh-text-muted)]">
                  <span aria-hidden="true" style={{ backgroundColor: goalDotVar(goalId) }} className="h-2 w-2 rounded-[2px]" />
                  <span>{projectName}</span>
                </span>
              )}
              {dayLabel && (
                <Badge tone={dueTone} icon={<Icon name="clock" className="h-3 w-3" aria-hidden="true" />}>
                  {hardBy ? `${dayLabel} · Hard` : dayLabel}
                </Badge>
              )}
            </div>

            {onOpenTask ? (
              <button
                type="button"
                onClick={onOpenTask}
                className={cn(
                  TITLE_CLS,
                  "group/title flex items-center gap-1 text-left transition-colors hover:text-[var(--eh-text)] focus-visible:outline-none focus-visible:underline",
                )}
              >
                <span className="line-clamp-2">{title}</span>
                <Icon
                  name="arrow-up-right"
                  className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)] opacity-0 transition-opacity group-hover/title:opacity-100"
                  aria-hidden="true"
                />
              </button>
            ) : (
              <h3 className={TITLE_CLS}>{title}</h3>
            )}
          </div>
        </div>

        {/* Question + Context + Brief bullets */}
        {connectionAuth && (
          <div
            data-testid={`connection-auth-card-${connectionAuth.connectionId}`}
            className="flex flex-col gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-3.5"
          >
            <div className="flex flex-wrap items-center gap-2">
              <Icon name="plug-zap" className="h-4 w-4 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
              <Badge tone="warn">Sign-in expired</Badge>
              <span className="text-caption font-medium text-[var(--eh-text)]">{connectionAuth.label}</span>
              {connectionAuth.dependents && (connectionAuth.dependents.tasks > 0 || connectionAuth.dependents.steps > 0) && (
                <span className="text-caption text-[var(--eh-text-muted)]">
                  {connectionAuth.dependents.steps > 0
                    ? `${connectionAuth.dependents.steps} ${connectionAuth.dependents.steps === 1 ? "step" : "steps"} paused — exact resume once signed in`
                    : `${connectionAuth.dependents.tasks} ${connectionAuth.dependents.tasks === 1 ? "task" : "tasks"} waiting`}
                </span>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="primary"
                data-testid={`reconnect-connection-${connectionAuth.connectionId}`}
                loading={connectionAuth.reconnecting}
                onClick={() => fireAndForget(connectionAuth.onReconnect())}
              >
                Sign in &amp; resume
              </Button>
              {connectionAuth.onSnooze && (
                <Button
                  size="sm"
                  variant="secondary"
                  data-testid={`snooze-connection-${connectionAuth.connectionId}`}
                  disabled={connectionAuth.reconnecting}
                  onClick={() => fireAndForget(connectionAuth.onSnooze!())}
                >
                  Snooze 24h
                </Button>
              )}
              {connectionAuth.onOpenConnections && (
                <Button size="sm" variant="ghost" onClick={connectionAuth.onOpenConnections}>
                  Open Connections
                </Button>
              )}
            </div>
          </div>
        )}

        <div className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-3 py-2.5">
          <p className="text-list font-medium leading-relaxed text-[var(--eh-text)]">{decision.question}</p>
          {decision.context && <p className="text-caption leading-relaxed text-[var(--eh-text-muted)]">{decision.context}</p>}
          {resolvedGate !== "handoff" && decision.brief && decision.brief.length > 0 && (
            <ul className="flex list-disc flex-col gap-1 pl-4 text-caption leading-relaxed text-[var(--eh-text-muted)]">
              {decision.brief.map((bullet, idx) => (
                <li key={`${itemKey}-brief-${idx}`}>{bullet}</li>
              ))}
            </ul>
          )}
        </div>

        {/* Gate-specific Surface Layer */}
        {gateBody}

        {/* Tier 3 shortcut / early release feedback notice */}
        {holdWarning}

        {/* Interactive X Post Reply Cards */}
        {xCards}
      </CardBody>

      {/* Layer 2 Progressive Disclosure Footer */}
      {(evidenceCount > 0 || onOpenTask || onOpenApprovals) && (
        <>
          <button
            type="button"
            data-testid={`evidence-toggle-${approval ? `approval-${approval.id}` : taskId}`}
            aria-expanded={evidenceOpen}
            onClick={() => setEvidenceOpen((prev) => !prev)}
            className="flex w-full items-center justify-between border-t border-[var(--eh-border-subtle)] px-4.5 py-2.5 text-left text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
          >
            <span>
              {evidenceOpen ? "Hide" : "Show"} evidence &amp; history{evidenceCount > 0 ? ` (${evidenceCount})` : ""}
            </span>
            <Icon name={evidenceOpen ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          </button>

          {evidenceOpen && (
            <div
              data-testid={`evidence-drawer-${approval ? `approval-${approval.id}` : taskId}`}
              className="flex flex-col gap-3 border-t border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-4.5 py-3.5 text-caption"
            >
              {evidence?.body && (
                <EvidenceSection title="Task details">
                  <p className="leading-relaxed text-[var(--eh-text-muted)]">{evidence.body}</p>
                </EvidenceSection>
              )}

              {approval?.payloadHash && (
                <div className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-3 py-2">
                  <div className="flex min-w-0 items-center gap-2 text-[var(--eh-text-muted)]">
                    <Icon name="lock" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                    <span className="shrink-0">Bound SHA-256:</span>
                    <code className="truncate font-mono text-micro text-[var(--eh-text)]">{approval.payloadHash}</code>
                  </div>
                  <Button size="sm" variant="ghost" onClick={handleCopyHash}>
                    {copiedHash ? "Copied" : "Copy"}
                  </Button>
                </div>
              )}

              {approval?.files && approval.files.length > 0 && (
                <EvidenceSection title={`Attached files (${approval.files.length})`}>
                  {approval.files.map((f, idx) => (
                    <div key={`${f.sha256}-${idx}`} className="flex items-center justify-between gap-2 text-caption">
                      <span className="inline-flex min-w-0 items-center gap-1.5 font-medium text-[var(--eh-text)]">
                        <Icon name="file-text" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
                        <span className="truncate">{f.name}</span>
                        <Badge tone="neutral">{formatBytes(f.size)}</Badge>
                      </span>
                      <span className="shrink-0 font-mono text-micro text-[var(--eh-text-faint)]">sha256: {shortSha(f.sha256)}</span>
                    </div>
                  ))}
                </EvidenceSection>
              )}

              {nonXArtifacts.length > 0 && (
                <EvidenceSection title="Artifacts">
                  <div className="flex flex-wrap gap-1.5">
                    {nonXArtifacts.map((art) => (
                      <Chip
                        key={art.id}
                        label={art.name}
                        leading={<Icon name="file-text" className="h-3 w-3" aria-hidden="true" />}
                        onClick={() => openArtifact(art)}
                      />
                    ))}
                  </div>
                </EvidenceSection>
              )}

              {evidence?.history && evidence.history.length > 0 && (
                <EvidenceSection title="History">
                  {evidence.history.slice(0, 4).map((moment, idx) => (
                    <div key={`${itemKey}-hist-${idx}`} className="flex items-baseline justify-between gap-3 text-caption">
                      <span className="text-[var(--eh-text-muted)]">{moment.text}</span>
                      <span className="shrink-0 font-mono text-micro text-[var(--eh-text-faint)]">{formatRelativeTime(moment.at)}</span>
                    </div>
                  ))}
                </EvidenceSection>
              )}

              {evidence?.runs && evidence.runs.length > 0 && (
                <EvidenceSection title="Recent runs">
                  {evidence.runs.slice(0, 3).map((run) => (
                    <div key={run.id} className="flex items-center justify-between gap-2 text-caption">
                      <span className="truncate font-medium text-[var(--eh-text)]">{run.title ?? run.thread}</span>
                      <Badge tone={run.status === "done" ? "success" : "neutral"}>{run.status ?? "run"}</Badge>
                    </div>
                  ))}
                </EvidenceSection>
              )}

              {(onOpenTask || onOpenApprovals) && (
                <div className="flex items-center justify-end gap-2">
                  {onOpenApprovals && (
                    <Button
                      size="sm"
                      variant="ghost"
                      iconRight={<Icon name="arrow-up-right" className="h-3 w-3" aria-hidden="true" />}
                      onClick={onOpenApprovals}
                    >
                      Inspect in Approvals
                    </Button>
                  )}
                  {onOpenTask && (
                    <Button
                      size="sm"
                      variant="ghost"
                      iconRight={<Icon name="arrow-up-right" className="h-3 w-3" aria-hidden="true" />}
                      onClick={onOpenTask}
                    >
                      Open full task
                    </Button>
                  )}
                </div>
              )}
            </div>
          )}
        </>
      )}
    </Card>
  );
}

export type { ApprovalDecision };
