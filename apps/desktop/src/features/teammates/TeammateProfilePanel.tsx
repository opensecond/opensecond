import { Suspense, lazy, useState } from "react";
import type {
  Agent,
  AgentPrincipalKind,
  AgentRow,
  AgentSupervisionAction,
  AgentVisibilityMode,
  AgentEscalationPolicy,
  Approver,
  Policy,
  SpaceView,
  TrustedRequester,
} from "@/api/types.ts";
import { Badge, Button, CastTile, Icon, Input, Select, Switch, cn } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import {
  CONFIGURABLE_POLICY_KINDS,
  CORE_LOCKED_POLICIES,
  MONTHLY_LIMIT_PRESETS,
  adjustTeammatePrompt,
  approvalsSummary,
  formatCompactUsd,
  humanRoleSummary,
  monthlyLimitSummary,
  type ChiefOfStaff,
} from "./spaceTeammates.ts";

const LazyTeammateAdvancedView = lazy(() => import("./TeammateAdvancedView.tsx"));

export type ProfileSubView = "home" | "approvals" | "limit" | "advanced";

export interface TeammateProfilePanelProps {
  agent: Agent;
  allAgents: readonly AgentRow[];
  spaceName: string;
  chief: ChiefOfStaff;
  policies: readonly Policy[];
  approvers: readonly Approver[];
  requesters: readonly TrustedRequester[];
  spaces: readonly SpaceView[];
  busy?: boolean;
  onToggleEnabled: (enabled: boolean) => void;
  onMessage: () => void;
  onAskChiefAdjust: (prompt: string) => void;
  onOpenApprovalHistory: () => void;
  onSaveLimit: (limitCents: number | null) => void;
  onSavePolicy: (kind: string, approver: string) => void;
  onSavePersona: (persona: string | null) => void;
  onChangePrincipalKind: (kind: AgentPrincipalKind) => void;
  onSaveSupervision: (change: {
    reportsTo?: string | null;
    visibilityMode?: AgentVisibilityMode;
    escalationPolicy?: AgentEscalationPolicy;
  }) => void;
  onSupervisionAction: (action: AgentSupervisionAction) => void;
  onAddApprover: (name: string, webhookUrl: string) => void;
  onRemoveApprover: (id: string) => void;
  onAddRequester: (label: string) => void;
  onRemoveRequester: (index: number) => void;
  onBrainSaved: (brain: NonNullable<Agent["brain"]>) => void;
  onDelete: () => void;
}

/**
 * Calm, minimal Teammate profile view: Hero Header, `Message` + `Ask [Chief] to adjust`,
 * compact 2-row `Approvals` & `Monthly limit` summary card (zero toggles on main surface),
 * and one quiet `Manual & advanced settings >` bottom row.
 */
export function TeammateProfilePanel(props: TeammateProfilePanelProps) {
  const { agent, spaceName, chief, policies, approvers, busy = false } = props;
  const [subView, setSubView] = useState<ProfileSubView>("home");
  const isMain = agent.id === "main";
  const savedLimit = agent.budget?.limitCents ?? agent.budgetLimitCents ?? null;
  const spent = agent.budget?.subtreeSpentCents ?? agent.budgetSpentCents ?? 0;
  const isPreset = MONTHLY_LIMIT_PRESETS.some((p) => p.cents === savedLimit);
  const [customMode, setCustomMode] = useState(!isPreset && savedLimit !== null);
  const [limitCents, setLimitCents] = useState<number | null>(savedLimit);
  const [limitDraft, setLimitDraft] = useState(savedLimit != null ? String(savedLimit / 100) : "");

  if (subView === "advanced") {
    return (
      <Suspense fallback={<div className="p-6 text-center text-meta text-[var(--eh-text-muted)]">Loading settings…</div>}>
        <LazyTeammateAdvancedView
          agent={agent}
          allAgents={props.allAgents}
          policies={policies}
          approvers={approvers}
          requesters={props.requesters}
          spaces={props.spaces}
          busy={busy}
          onSavePersona={props.onSavePersona}
          onChangePrincipalKind={props.onChangePrincipalKind}
          onSaveSupervision={props.onSaveSupervision}
          onSupervisionAction={props.onSupervisionAction}
          onSavePolicy={props.onSavePolicy}
          onAddApprover={props.onAddApprover}
          onRemoveApprover={props.onRemoveApprover}
          onAddRequester={props.onAddRequester}
          onRemoveRequester={props.onRemoveRequester}
          onBrainSaved={props.onBrainSaved}
          onDelete={props.onDelete}
          onBack={() => setSubView("home")}
        />
      </Suspense>
    );
  }

  if (subView === "approvals") {
    const opts = [
      { value: "owner", label: "Ask you" },
      { value: "none", label: "Auto-allow" },
      ...approvers.map((a) => ({ value: a.id, label: a.name })),
    ];
    return (
      <div
        data-testid="teammate-approvals-view"
        className="flex flex-col gap-4 rounded-[18px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-5"
      >
        <div className="flex items-center justify-between gap-2">
          <button
            type="button"
            className="flex items-center gap-1 text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
            onClick={() => setSubView("home")}
          >
            <span aria-hidden="true">←</span>
            <span>Back to {agent.name}</span>
          </button>
          <span className="text-caption font-semibold text-[var(--eh-text)]">Approvals</span>
        </div>

        {agent.pendingApprovals > 0 && (
          <Button size="sm" variant="primary" onClick={props.onOpenApprovalHistory}>
            Review {agent.pendingApprovals} waiting for your OK
          </Button>
        )}

        <div className="flex flex-col gap-2">
          <span className="text-caption font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Always asks you</span>
          <div className="overflow-hidden rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface)]">
            {CORE_LOCKED_POLICIES.map((p, idx) => (
              <div
                key={p.kind}
                className={cn(
                  "flex items-center justify-between px-3 py-2 text-caption",
                  idx > 0 && "border-t border-[var(--eh-border-subtle)]",
                )}
              >
                <span className="text-[var(--eh-text)]">{p.label}</span>
                <Badge tone="neutral">Always you</Badge>
              </div>
            ))}
          </div>
        </div>

        {!isMain && (
          <div className="flex flex-col gap-2">
            <span className="text-caption font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Other actions</span>
            {CONFIGURABLE_POLICY_KINDS.map((p) => {
              const found = policies.find((item) => item.kind === p.kind);
              return (
                <div key={p.kind} className="flex items-center justify-between gap-3">
                  <span className="text-caption text-[var(--eh-text)]">{p.label}</span>
                  <div className="w-[155px] shrink-0">
                    <Select value={found?.approver ?? "owner"} onChange={(v) => props.onSavePolicy(p.kind, v)} options={opts} />
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    );
  }

  if (subView === "limit") {
    const save = () => {
      if (!customMode) {
        props.onSaveLimit(limitCents);
        setSubView("home");
        return;
      }
      const clean = limitDraft.trim();
      if (!clean) {
        props.onSaveLimit(null);
        setSubView("home");
        return;
      }
      const parsed = Number(clean);
      if (Number.isFinite(parsed) && parsed >= 0) {
        props.onSaveLimit(Math.round(parsed * 100));
        setSubView("home");
      }
    };
    return (
      <div
        data-testid="teammate-limit-view"
        className="flex flex-col gap-4 rounded-[18px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-5"
      >
        <div className="flex items-center justify-between gap-2">
          <button
            type="button"
            className="flex items-center gap-1 text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
            onClick={() => setSubView("home")}
          >
            <span aria-hidden="true">←</span>
            <span>Back to {agent.name}</span>
          </button>
          <span className="text-caption font-semibold text-[var(--eh-text)]">Monthly limit</span>
        </div>

        {spent > 0 && (
          <div className="flex items-center justify-between rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface)] px-3.5 py-2.5 text-meta">
            <span className="text-[var(--eh-text-muted)]">Used this month</span>
            <span className="font-semibold text-[var(--eh-text)] tabular-nums">{formatCompactUsd(spent)}</span>
          </div>
        )}

        <div className="flex flex-wrap gap-2">
          {MONTHLY_LIMIT_PRESETS.map((preset) => {
            const picked = !customMode && limitCents === preset.cents;
            return (
              <button
                key={preset.label}
                type="button"
                data-testid={`limit-preset-${preset.cents ?? "none"}`}
                onClick={() => {
                  setCustomMode(false);
                  setLimitCents(preset.cents);
                }}
                className={cn(
                  "rounded-full border px-3.5 py-1.5 text-caption font-semibold transition-colors",
                  picked
                    ? "border-[var(--eh-text)] bg-[var(--eh-text)]"
                    : "border-[var(--eh-border)] bg-[var(--eh-surface)] text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
                )}
                style={picked ? { color: "var(--eh-cta-fg)" } : undefined}
              >
                {preset.label}
              </button>
            );
          })}
          <button
            type="button"
            data-testid="limit-preset-custom"
            onClick={() => setCustomMode(true)}
            className={cn(
              "rounded-full border px-3.5 py-1.5 text-caption font-semibold transition-colors",
              customMode
                ? "border-[var(--eh-text)] bg-[var(--eh-text)]"
                : "border-[var(--eh-border)] bg-[var(--eh-surface)] text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
            )}
            style={customMode ? { color: "var(--eh-cta-fg)" } : undefined}
          >
            Custom
          </button>
        </div>

        {customMode && (
          <Input
            label="Monthly limit (USD)"
            data-testid="teammate-limit-input"
            value={limitDraft}
            onChange={(e) => setLimitDraft(e.target.value)}
            placeholder="e.g. 40"
          />
        )}

        <p className="text-caption text-[var(--eh-text-muted)]">Pauses automatically and asks you if the monthly limit is reached.</p>

        <Button
          size="sm"
          variant="primary"
          style={{ color: "var(--eh-cta-fg)" }}
          data-testid="teammate-limit-save"
          disabled={busy}
          onClick={save}
        >
          Save limit
        </Button>
      </div>
    );
  }

  return (
    <div
      data-testid="teammate-profile"
      className="flex flex-col gap-5 rounded-[18px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-6"
    >
      {/* Clean Hero Header */}
      <div className="flex flex-col items-center gap-2.5 text-center">
        <CastTile
          role={isMain ? "lead" : castRoleFor({ id: agent.id, name: agent.name })}
          size={64}
          radius={18}
          state={!agent.enabled ? "resting" : agent.pendingApprovals > 0 ? "waiting" : "idle"}
        />
        <h2 className="mt-1 text-page-title font-bold tracking-[-0.025em] text-[var(--eh-text)]">{agent.name}</h2>
        <div className="flex items-center gap-2">
          <span
            data-testid="teammate-space-pill"
            className="rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface)] px-2.5 py-0.5 text-caption font-semibold text-[var(--eh-text-muted)]"
          >
            {spaceName}
          </span>
          {isMain && <span className="text-caption text-[var(--eh-text-faint)]">Main assistant</span>}
        </div>
        <p className="max-w-[340px] text-meta text-[var(--eh-text-muted)]">{humanRoleSummary(agent, spaceName)}</p>
        <div className="mt-1 flex items-center gap-2 rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface)] px-3.5 py-1.5">
          <span
            aria-hidden="true"
            className={cn("h-2 w-2 rounded-full", agent.enabled ? "bg-[var(--eh-success)]" : "bg-[var(--eh-text-faint)]")}
          />
          <span className="text-caption font-semibold text-[var(--eh-text)]">{agent.enabled ? "Active" : "Paused"}</span>
          {!isMain && (
            <Switch
              data-testid="teammate-active-switch"
              checked={agent.enabled}
              onCheckedChange={props.onToggleEnabled}
              aria-label={`Enable ${agent.name}`}
            />
          )}
        </div>
      </div>

      {/* Two Clear Human Primary Actions */}
      <div className="flex flex-col gap-2">
        <Button
          size="md"
          variant="primary"
          className="w-full"
          style={{ color: "var(--eh-cta-fg)" }}
          data-testid="teammate-message-btn"
          iconLeft={<Icon name="message" className="h-4 w-4" aria-hidden="true" />}
          onClick={props.onMessage}
        >
          Message
        </Button>
        <Button
          size="md"
          variant="secondary"
          className="w-full"
          data-testid="teammate-adjust-btn"
          iconLeft={<Icon name="sparkles" className="h-4 w-4" aria-hidden="true" />}
          onClick={() => props.onAskChiefAdjust(adjustTeammatePrompt(agent))}
        >
          Ask {chief.name} to adjust
        </Button>
      </div>

      {/* Compact 2-Row Human Summary Card (zero toggles on main surface) */}
      <div
        data-testid="teammate-summary-card"
        className="overflow-hidden rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface)]"
      >
        <button
          type="button"
          data-testid="teammate-open-approvals"
          onClick={() => setSubView("approvals")}
          className="flex w-full items-center justify-between gap-3 px-4 py-3 text-left transition-colors hover:bg-[var(--eh-hover)]"
        >
          <div className="min-w-0">
            <div className="text-row font-semibold text-[var(--eh-text)]">Approvals</div>
            <div className="truncate text-caption text-[var(--eh-text-muted)]">{approvalsSummary(agent, policies)}</div>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {agent.pendingApprovals > 0 && <span aria-hidden="true" className="h-2 w-2 rounded-full bg-[var(--eh-sun)]" />}
            <Icon name="chevron-right" className="h-4 w-4 text-[var(--eh-text-faint)]" aria-hidden="true" />
          </div>
        </button>

        <button
          type="button"
          data-testid="teammate-open-limit"
          onClick={() => {
            setCustomMode(!isPreset && savedLimit !== null);
            setLimitCents(savedLimit);
            setLimitDraft(savedLimit != null ? String(savedLimit / 100) : "");
            setSubView("limit");
          }}
          className="flex w-full items-center justify-between gap-3 border-t border-[var(--eh-border-subtle)] px-4 py-3 text-left transition-colors hover:bg-[var(--eh-hover)]"
        >
          <div className="min-w-0">
            <div className="text-row font-semibold text-[var(--eh-text)]">Monthly limit</div>
            <div className="truncate text-caption text-[var(--eh-text-muted)]">{monthlyLimitSummary(agent)}</div>
          </div>
          <Icon name="chevron-right" className="h-4 w-4 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
        </button>
      </div>

      {/* One Quiet Bottom Row */}
      <button
        type="button"
        data-testid="teammate-open-advanced"
        onClick={() => setSubView("advanced")}
        className="flex w-full items-center justify-between rounded-[12px] border border-[var(--eh-border-subtle)] px-4 py-2.5 text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
      >
        <span>Manual &amp; advanced settings</span>
        <Icon name="chevron-right" className="h-4 w-4 text-[var(--eh-text-faint)]" aria-hidden="true" />
      </button>
    </div>
  );
}
