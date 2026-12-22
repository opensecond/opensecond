import { useEffect, useState, type ReactNode } from "react";
import type { AgentEscalationPolicy, AgentRow, AgentSupervisionChange } from "@/api/types.ts";
import { Badge, Button, Icon, Input, Switch, Textarea, cn } from "@/design-system/index.ts";
import {
  BUDGET_PRESETS,
  ESCALATION_CHOICES,
  VISIBILITY_CHOICES,
  activeBudgetPreset,
  friendlyBudgetLine,
  friendlyStatus,
  friendlyWorksWithOption,
  isPauseAndAskMeEnabled,
  parseBudgetDollarsToCents,
  pauseAndAskMePatch,
} from "./agentFriendly.ts";

const WRAP_CENTER = "flex flex-wrap items-center gap-1.5";
export const CARD_CLS = "rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-3";
export const SELECT_CLS = "h-8 rounded-md border border-[var(--eh-border)] bg-[var(--eh-surface)] px-2 text-meta text-[var(--eh-text)]";
export const FIELD_CLS = "flex flex-col gap-1 text-caption text-[var(--eh-text-muted)]";
export const FOCUS_CLS = "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]";
export const CAP_CLS = "text-caption text-[var(--eh-text-muted)]";
export const H3_CLS = "text-list font-semibold text-[var(--eh-text)]";
export const DIV_TOP = "border-t border-[var(--eh-border-subtle)] pt-3";
export const GRID2 = "grid grid-cols-1 gap-2.5 sm:grid-cols-2";
export const COL2 = "flex flex-col gap-2";
export const COL3 = "flex flex-col gap-3";
const BETWEEN = "flex items-center justify-between gap-2";
const ROW_2 = "flex items-center gap-2";

export function BudgetBar({ budget, testId }: { budget: NonNullable<ReturnType<typeof friendlyBudgetLine>>; testId?: string }) {
  const fill = budget.tone === "brake" ? "bg-[var(--eh-danger)]" : budget.tone === "warn" ? "bg-[var(--eh-sun)]" : "bg-[var(--eh-success)]";
  return (
    <div className="flex flex-col gap-1" data-testid={testId}>
      <div className={cn(BETWEEN, CAP_CLS)}>
        <span>Monthly limit</span>
        <span className="tabular-nums">{budget.label}</span>
      </div>
      <div className="h-1.5 overflow-hidden rounded-full bg-[var(--eh-pressed)]">
        <div className={cn("h-full rounded-full", fill)} style={{ width: `${budget.pct}%` }} />
      </div>
    </div>
  );
}

export function TeammateProfileHeader({
  agent,
  avatar,
  subtitle,
  busy,
  actions,
  toggleTestId,
  onToggleEnabled,
}: {
  agent: AgentRow;
  avatar: ReactNode;
  subtitle: string;
  busy?: boolean;
  actions?: ReactNode;
  toggleTestId?: string;
  onToggleEnabled: (next: boolean) => void;
}) {
  const st = friendlyStatus(agent);
  const isMain = agent.id === "main";
  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <div className="flex min-w-0 items-center gap-3">
        {avatar}
        <div className="min-w-0">
          <div className={WRAP_CENTER}>
            <span className="truncate text-body font-semibold text-[var(--eh-text)]">{agent.name}</span>
            <Badge tone={st.tone}>{st.label}</Badge>
          </div>
          <p className={cn("truncate", CAP_CLS)}>{subtitle}</p>
        </div>
      </div>
      <div className={ROW_2}>
        {actions}
        {!isMain ? (
          <div className={ROW_2}>
            <span className="text-caption font-medium text-[var(--eh-text)]">{agent.enabled ? "Active" : "Paused"}</span>
            <span data-testid={toggleTestId}>
              <Switch
                checked={agent.enabled}
                disabled={busy}
                aria-label={`Active status for ${agent.name}`}
                onCheckedChange={onToggleEnabled}
              />
            </span>
          </div>
        ) : (
          <span className={CAP_CLS}>Your main assistant</span>
        )}
      </div>
    </div>
  );
}

export function AdvancedAiToggle({
  open,
  summary,
  testId,
  onToggle,
}: {
  open: boolean;
  summary: string;
  testId: string;
  onToggle: () => void;
}) {
  return (
    <button
      type="button"
      data-testid={testId}
      aria-expanded={open}
      onClick={onToggle}
      className={cn(BETWEEN, "w-full gap-3 text-left", FOCUS_CLS)}
    >
      <span className="flex min-w-0 items-center gap-2.5">
        <span className="grid h-8 w-8 shrink-0 place-items-center rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)]">
          <Icon name="cpu" className="h-4 w-4 text-[var(--eh-text-muted)]" aria-hidden="true" />
        </span>
        <span className="min-w-0">
          <span className={cn("block", H3_CLS)}>AI &amp; Speed (Advanced)</span>
          <span className={cn("block truncate", CAP_CLS)}>Models, thinking speed &amp; technical details</span>
        </span>
      </span>
      <span className={cn("shrink-0", ROW_2)}>
        <span data-testid="agent-advanced-ai-summary">
          <Badge tone="neutral">{summary}</Badge>
        </span>
        <Icon name={open ? "chevron-up" : "chevron-down"} className="h-4 w-4 text-[var(--eh-text-muted)]" aria-hidden="true" />
      </span>
    </button>
  );
}

export function WhatTheyDoSection({
  isMain,
  savedValue,
  saving,
  inputTestId,
  saveTestId,
  onSave,
}: {
  isMain: boolean;
  savedValue: string;
  saving?: boolean;
  inputTestId: string;
  saveTestId: string;
  onSave: (clean: string | null) => Promise<void>;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  useEffect(() => {
    setDraft(null);
  }, [savedValue]);
  const value = draft ?? savedValue;
  const dirty = draft !== null && draft.trim() !== savedValue.trim();

  return (
    <>
      <div>
        <h3 className={H3_CLS}>What they do</h3>
        <p className={CAP_CLS}>Describe their role, tone, and what they should handle for you.</p>
      </div>
      {isMain ? (
        <p className={CAP_CLS}>Answers you directly across your Spaces and helps look after your teammates.</p>
      ) : (
        <>
          <Textarea
            data-testid={inputTestId}
            value={value}
            onChange={(e) => setDraft(e.target.value)}
            placeholder="e.g. Replies warmly to questions and drafts updates for your review."
            aria-label="What they do"
          />
          {dirty && (
            <div className="flex justify-end gap-2">
              <Button size="sm" variant="ghost" onClick={() => setDraft(null)}>
                Cancel
              </Button>
              <Button
                size="sm"
                variant="primary"
                data-testid={saveTestId}
                loading={saving}
                onClick={() => {
                  onSave(value.trim() || null)
                    .then(() => setDraft(null))
                    .catch(() => undefined);
                }}
              >
                Save changes
              </Button>
            </div>
          )}
        </>
      )}
    </>
  );
}

export function TeamLimitsSection({
  agent,
  managerCandidates,
  busy,
  mode,
  onPatch,
  onAction,
}: {
  agent: AgentRow;
  managerCandidates: readonly AgentRow[];
  busy: boolean;
  mode: "drawer" | "settings";
  onPatch: (change: AgentSupervisionChange) => void;
  onAction: (action: "takeover" | "resolve") => void;
}) {
  const preset = activeBudgetPreset(agent.budgetLimitCents);
  const [customOpen, setCustomOpen] = useState(preset === "custom");
  const [budgetDraft, setBudgetDraft] = useState(agent.budgetLimitCents != null ? (agent.budgetLimitCents / 100).toFixed(2) : "");
  useEffect(() => {
    setCustomOpen(preset === "custom");
    setBudgetDraft(agent.budgetLimitCents != null ? (agent.budgetLimitCents / 100).toFixed(2) : "");
  }, [agent.id, agent.budgetLimitCents, preset]);

  const budget = friendlyBudgetLine(agent);
  const showCustom = customOpen || preset === "custom";
  const d = mode === "drawer";
  const id = agent.id;
  const tid = (a: string, b?: string) => (d ? a : b);
  const presetPrefix = d ? `org-budget-preset-${id}-` : "settings-agent-limit-";

  return (
    <>
      <h3 className={H3_CLS}>Team &amp; limits</h3>
      <label className={FIELD_CLS}>
        Works with
        <select
          data-testid={tid(`org-reports-to-${id}`, "settings-agent-works-with")}
          disabled={id === "main" || busy}
          value={agent.reportsTo ?? ""}
          onChange={(e) => onPatch({ reportsTo: e.target.value || null })}
          className={cn(SELECT_CLS, "max-w-sm")}
        >
          <option value="">{friendlyWorksWithOption(null)}</option>
          {managerCandidates.map((c) => (
            <option key={c.id} value={c.id}>
              {friendlyWorksWithOption(c.name)}
            </option>
          ))}
        </select>
      </label>

      <div className={COL2}>
        {budget ? (
          <BudgetBar budget={budget} testId={tid(`org-budget-${id}`)} />
        ) : (
          <div className={cn(BETWEEN, "text-caption")}>
            <span className="font-medium text-[var(--eh-text)]">Monthly limit</span>
            <span className="text-[var(--eh-text-muted)]">No limit</span>
          </div>
        )}
        <div className="flex flex-wrap gap-1.5">
          {BUDGET_PRESETS.map((p) => (
            <Button
              key={p.key}
              size="sm"
              variant={!customOpen && preset === p.key ? "primary" : "secondary"}
              data-testid={`${presetPrefix}${p.key}`}
              disabled={busy}
              onClick={() => {
                setCustomOpen(false);
                setBudgetDraft(p.cents != null ? (p.cents / 100).toFixed(2) : "");
                onPatch({ budgetLimitCents: p.cents });
              }}
            >
              {p.label}
            </Button>
          ))}
          <Button
            size="sm"
            variant={showCustom ? "primary" : "secondary"}
            data-testid={`${presetPrefix}custom`}
            disabled={busy}
            onClick={() => setCustomOpen(true)}
          >
            Custom
          </Button>
        </div>
        {showCustom && (
          <div className="flex flex-wrap items-end gap-2 pt-1">
            <div className="min-w-[160px] max-w-xs flex-1">
              <Input
                label="Custom monthly limit (USD)"
                data-testid={tid(`org-budget-input-${id}`)}
                value={budgetDraft}
                onChange={(e) => setBudgetDraft(e.target.value)}
                placeholder="e.g. 15"
                inputSize="sm"
                disabled={busy}
              />
            </div>
            <Button
              size="sm"
              variant="secondary"
              disabled={busy}
              data-testid={tid(`org-budget-save-${id}`)}
              onClick={() => {
                const parsed = parseBudgetDollarsToCents(budgetDraft);
                if (parsed !== "invalid") onPatch({ budgetLimitCents: parsed });
              }}
            >
              Save limit
            </Button>
          </div>
        )}
      </div>

      <div className={cn(BETWEEN, "items-start gap-3", DIV_TOP)}>
        <div>
          <div className="text-caption font-medium text-[var(--eh-text)]">Pause &amp; ask me if reached</div>
          <p className={CAP_CLS}>Pauses work and asks you directly when they hit their limit or get stuck.</p>
        </div>
        <span data-testid={tid(`org-pause-on-limit-${id}`, "settings-agent-pause-on-limit")}>
          <Switch
            checked={isPauseAndAskMeEnabled(agent)}
            disabled={busy}
            aria-label="Pause and ask me if reached"
            onCheckedChange={(checked) => onPatch(pauseAndAskMePatch(agent, checked))}
          />
        </span>
      </div>

      {(agent.reportsTo || agent.escalationNote) && (
        <div className="flex flex-wrap gap-2">
          {agent.reportsTo && (
            <Button
              size="sm"
              variant="secondary"
              disabled={busy}
              data-testid={tid(`org-takeover-${id}`)}
              onClick={() => onAction("takeover")}
            >
              Move to Home
            </Button>
          )}
          {agent.escalationNote && (
            <Button size="sm" variant="ghost" disabled={busy} data-testid={tid(`org-resolve-${id}`)} onClick={() => onAction("resolve")}>
              Mark resolved
            </Button>
          )}
        </div>
      )}
    </>
  );
}

export function AdvancedRoutingFields({
  agent,
  busy,
  visPrefix,
  escTestId,
  idTestId,
  extra,
  onPatch,
}: {
  agent: AgentRow;
  busy: boolean;
  visPrefix?: string;
  escTestId?: string;
  idTestId: string;
  extra?: ReactNode;
  onPatch: (change: AgentSupervisionChange) => void;
}) {
  const current = agent.visibilityMode ?? "auto";
  return (
    <div className={cn("flex flex-col gap-3", DIV_TOP)}>
      <div className={COL2}>
        <span className="text-caption font-medium text-[var(--eh-text-muted)]">Where they appear</span>
        <div className="flex flex-wrap gap-1.5" role="group" aria-label={`Where ${agent.name} appears`}>
          {VISIBILITY_CHOICES.map((opt) => (
            <Button
              key={opt.mode}
              size="sm"
              variant={current === opt.mode ? "primary" : "ghost"}
              data-testid={visPrefix ? `${visPrefix}${opt.mode}` : undefined}
              disabled={busy || (agent.id === "main" && opt.mode === "team_drawer")}
              onClick={() => onPatch({ visibilityMode: opt.mode })}
            >
              {opt.label}
            </Button>
          ))}
        </div>
      </div>

      <div className={GRID2}>
        <label className={FIELD_CLS}>
          When they need help
          <select
            data-testid={escTestId}
            disabled={busy}
            value={agent.escalationPolicy ?? "one_hop"}
            onChange={(e) => onPatch({ escalationPolicy: e.target.value as AgentEscalationPolicy })}
            className={SELECT_CLS}
          >
            {ESCALATION_CHOICES.map((opt) => (
              <option key={opt.policy} value={opt.policy}>
                {opt.label}
              </option>
            ))}
          </select>
        </label>
        {extra}
      </div>

      <div data-testid={idTestId} className={cn(BETWEEN, "border-t border-[var(--eh-border-subtle)] pt-2.5", CAP_CLS)}>
        <span>Agent ID</span>
        <code className="text-micro text-[var(--eh-text)]">{agent.id}</code>
      </div>
    </div>
  );
}
