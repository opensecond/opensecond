import { Suspense, lazy, useState } from "react";
import type {
  Agent,
  AgentEscalationPolicy,
  AgentPrincipalKind,
  AgentRow,
  AgentSupervisionAction,
  AgentVisibilityMode,
  Approver,
  Policy,
  RoomRow,
  SpaceView,
  TrustedRequester,
} from "@/api/types.ts";
import { Badge, BotIconMark, Button, CastTile, Icon, Input, Select, Switch, cn, type IconName } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { LeadStar, SpaceIcon } from "./SpaceTeammateList.tsx";
import {
  CONFIGURABLE_POLICY_KINDS,
  CORE_LOCKED_POLICIES,
  MONTHLY_LIMIT_PRESETS,
  adjustTeammatePrompt,
  approvalsSummary,
  formatCompactUsd,
  humanRoleSummary,
  monthlyLimitSummary,
  waitingSummaryOf,
  type ChiefOfStaff,
} from "./spaceTeammates.ts";

const LazyTeammateAdvancedView = lazy(() => import("./TeammateAdvancedView.tsx"));

export interface TeammateProfileOps {
  toggle: (enabled: boolean) => void;
  msg: () => void;
  adjust: (prompt: string) => void;
  history: () => void;
  limit: (limitCents: number | null) => void;
  policy: (kind: string, approver: string) => void;
  persona: (persona: string | null) => void;
  kind: (kind: AgentPrincipalKind) => void;
  sup: (change: { reportsTo?: string | null; visibilityMode?: AgentVisibilityMode; escalationPolicy?: AgentEscalationPolicy }) => void;
  supAct: (action: AgentSupervisionAction) => void;
  addApp: (name: string, webhookUrl: string) => void;
  rmApp: (id: string) => void;
  addReq: (label: string) => void;
  rmReq: (index: number) => void;
  brain: (brain: NonNullable<Agent["brain"]>) => void;
  del: () => void;
}

export interface TeammateProfilePanelProps {
  agent: Agent;
  allAgents: readonly AgentRow[];
  room?: RoomRow;
  spaceName: string;
  isPersonalSpace?: boolean;
  bare?: boolean;
  chief: ChiefOfStaff;
  policies: readonly Policy[];
  approvers: readonly Approver[];
  requesters: readonly TrustedRequester[];
  spaces: readonly SpaceView[];
  busy?: boolean;
  ops: TeammateProfileOps;
}

const PILL =
  "inline-flex h-[34px] items-center gap-1.5 rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3 text-list";
const ROW = "flex items-center justify-between gap-2";
const inkFg = { color: "var(--eh-cta-fg)" };

/** Shared configurable action approval rows used by both Approvals subview and Advanced settings. */
export function PolicySelectRows({
  policies,
  approvers,
  onSave,
}: {
  policies: readonly Policy[];
  approvers: readonly Approver[];
  onSave: (kind: string, approver: string) => void;
}) {
  const opts = [
    { value: "owner", label: "Ask you" },
    { value: "none", label: "Auto-allow" },
    ...approvers.map((a) => ({ value: a.id, label: a.name })),
  ];
  return (
    <>
      {CONFIGURABLE_POLICY_KINDS.map((p) => (
        <div key={p.kind} className={ROW}>
          <span className="wk-xs">{p.label}</span>
          <div className="w-[160px] shrink-0">
            <Select
              value={policies.find((x) => x.kind === p.kind)?.approver ?? "owner"}
              onChange={(v) => onSave(p.kind, v)}
              options={opts}
            />
          </div>
        </div>
      ))}
    </>
  );
}

function SubHead({ name, title, onBack }: { name: string; title: string; onBack: () => void }) {
  return (
    <div className={ROW}>
      <button type="button" className="wk-xs wk-mt" onClick={onBack}>
        ← Back to {name}
      </button>
      <span className="wk-xs font-semibold">{title}</span>
    </div>
  );
}

function SummaryRow({
  icon,
  title,
  sub,
  testId,
  onClick,
}: {
  icon: IconName;
  title: string;
  sub: string;
  testId: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      data-testid={testId}
      onClick={onClick}
      className="flex w-full items-center gap-3.5 px-4 py-3.5 text-left hover:bg-[var(--eh-hover)]"
    >
      <span className="grid h-9 w-9 shrink-0 place-items-center rounded-[11px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]">
        <Icon name={icon} className="h-4 w-4" aria-hidden="true" />
      </span>
      <div className="min-w-0 flex-1">
        <div className="text-row font-semibold">{title}</div>
        <div className="wk-xs wk-mt truncate">{sub}</div>
      </div>
      <Icon name="chevron-right" className="wk-ft h-4 w-4 shrink-0" aria-hidden="true" />
    </button>
  );
}

/** Calm minimal Teammate profile matching W11.4L/D (bare on glowing canvas in split view, carded inside Drawer/Settings). */
export function TeammateProfilePanel(p: TeammateProfilePanelProps) {
  const {
    agent,
    room,
    spaceName,
    isPersonalSpace = agent.id === "main" || (agent.homeSpace ?? 1) === 1,
    bare = false,
    chief,
    policies,
    approvers,
    busy = false,
    ops,
  } = p;
  const [sub, setSub] = useState<"home" | "approvals" | "limit" | "advanced">("home");
  const isMain = agent.id === "main";
  const savedLimit = agent.budget?.limitCents ?? agent.budgetLimitCents ?? null;
  const spent = agent.budget?.subtreeSpentCents ?? agent.budgetSpentCents ?? 0;
  const isPreset = MONTHLY_LIMIT_PRESETS.some((x) => x.cents === savedLimit);
  const [custom, setCustom] = useState(!isPreset && savedLimit !== null);
  const [limitCents, setLimitCents] = useState<number | null>(savedLimit);
  const [draft, setDraft] = useState(savedLimit != null ? String(savedLimit / 100) : "");
  const waiting = waitingSummaryOf(agent, room);
  const home = () => setSub("home");

  if (sub === "advanced") {
    return (
      <div className={bare ? "w-full max-w-[560px]" : undefined}>
        <Suspense fallback={<div className="wk-meta wk-mt p-6 text-center">Loading…</div>}>
          <LazyTeammateAdvancedView {...p} onBack={home} />
        </Suspense>
      </div>
    );
  }

  if (sub === "approvals") {
    return (
      <div data-testid="teammate-approvals-view" className={cn("tm-sec gap-4 p-5", bare && "w-full max-w-[460px]")}>
        <SubHead name={agent.name} title="Approvals" onBack={home} />
        {(agent.pendingApprovals ?? 0) > 0 && (
          <Button size="sm" variant="primary" style={inkFg} onClick={ops.history}>
            Review {agent.pendingApprovals} waiting for your OK
          </Button>
        )}
        <div className="flex flex-col gap-2">
          <span className="wk-lbl">Always asks you</span>
          <div className="overflow-hidden rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface)]">
            {CORE_LOCKED_POLICIES.map((x, i) => (
              <div key={x.kind} className={cn(ROW, "wk-xs px-3 py-2", i > 0 && "border-t border-[var(--eh-border-subtle)]")}>
                <span>{x.label}</span>
                <Badge tone="neutral">Always you</Badge>
              </div>
            ))}
          </div>
        </div>
        {!isMain && (
          <div className="flex flex-col gap-2">
            <span className="wk-lbl">Other actions</span>
            <PolicySelectRows policies={policies} approvers={approvers} onSave={ops.policy} />
          </div>
        )}
      </div>
    );
  }

  if (sub === "limit") {
    const save = () => {
      if (!custom) {
        ops.limit(limitCents);
        return home();
      }
      const clean = draft.trim();
      const parsed = Number(clean);
      if (!clean || (Number.isFinite(parsed) && parsed >= 0)) {
        ops.limit(clean ? Math.round(parsed * 100) : null);
        home();
      }
    };
    const presets: readonly { label: string; cents: number | null | "custom"; testId: string }[] = [
      ...MONTHLY_LIMIT_PRESETS.map((x) => ({ ...x, testId: `limit-preset-${x.cents ?? "none"}` })),
      { label: "Custom", cents: "custom", testId: "limit-preset-custom" },
    ];
    return (
      <div data-testid="teammate-limit-view" className={cn("tm-sec gap-4 p-5", bare && "w-full max-w-[460px]")}>
        <SubHead name={agent.name} title="Monthly limit" onBack={home} />
        {spent > 0 && (
          <div className={cn(ROW, "wk-meta rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface)] px-3.5 py-2.5")}>
            <span className="wk-mt">Used this month</span>
            <span className="wk-num font-semibold">{formatCompactUsd(spent)}</span>
          </div>
        )}
        <div className="flex flex-wrap gap-2">
          {presets.map((x) => {
            const on = x.cents === "custom" ? custom : !custom && limitCents === x.cents;
            return (
              <button
                key={x.testId}
                type="button"
                data-testid={x.testId}
                onClick={() => (x.cents === "custom" ? setCustom(true) : (setCustom(false), setLimitCents(x.cents)))}
                className={cn(
                  "wk-xs rounded-full border px-3 py-1 font-semibold",
                  on ? "border-[var(--eh-text)] bg-[var(--eh-text)]" : "wk-mt border-[var(--eh-border)] bg-[var(--eh-surface)]",
                )}
                style={on ? inkFg : undefined}
              >
                {x.label}
              </button>
            );
          })}
        </div>
        {custom && (
          <Input
            label="Monthly limit (USD)"
            data-testid="teammate-limit-input"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            placeholder="e.g. 40"
          />
        )}
        <p className="wk-xs wk-mt">Pauses automatically and asks you if the monthly limit is reached.</p>
        <Button size="sm" variant="primary" style={inkFg} data-testid="teammate-limit-save" disabled={busy} onClick={save}>
          Save limit
        </Button>
      </div>
    );
  }

  return (
    <div
      data-testid="teammate-profile"
      className={cn("relative z-10 flex w-full flex-col items-center", bare ? "max-w-[460px]" : "tm-sec p-6")}
    >
      <div className="flex flex-col items-center gap-3 text-center">
        <span className={cn("relative", !agent.enabled && "opacity-75")}>
          <CastTile
            role={isMain ? "lead" : castRoleFor({ id: agent.id, name: agent.name })}
            size={80}
            radius={22}
            state={!agent.enabled ? "resting" : "idle"}
          />
          {isMain && <LeadStar />}
        </span>
        <h2 className="text-screen-title mt-1 font-bold tracking-[-0.03em]">{agent.name}</h2>
        <div className="flex flex-wrap items-center justify-center gap-2">
          <span data-testid="teammate-space-pill" className={cn(PILL, "wk-mt")}>
            <SpaceIcon personal={isPersonalSpace} />
            <span>{spaceName}</span>
          </span>
          <div className={cn(PILL, "tm-sw pr-2", agent.enabled && "font-semibold")}>
            <span aria-hidden="true" className={cn("wk-dot", agent.enabled && "ok")} />
            <span>{agent.enabled ? "Active" : "Paused"}</span>
            {!isMain && (
              <Switch
                data-testid="teammate-active-switch"
                checked={agent.enabled}
                onCheckedChange={ops.toggle}
                aria-label={`Enable ${agent.name}`}
              />
            )}
          </div>
        </div>
        <p className="wk-meta wk-mt max-w-[340px]">{humanRoleSummary(agent, spaceName)}</p>
      </div>

      {waiting && (
        <button
          type="button"
          data-testid="teammate-waiting-banner"
          className="wk-sunbox mt-4 inline-flex max-w-full items-center gap-2 rounded-full px-4 py-2 text-list text-[var(--eh-sun-text)]"
          onClick={ops.history}
        >
          <span aria-hidden="true" className="wk-dot sun" />
          <span className="truncate">
            <b>{waiting.label}</b>
            {waiting.detail && <span className="opacity-85"> · {waiting.detail}</span>}
          </span>
          <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
        </button>
      )}

      <div className="mt-5 flex flex-wrap justify-center gap-2.5">
        <button type="button" className="wk-btn ink lg" style={inkFg} data-testid="teammate-message-btn" onClick={ops.msg}>
          <Icon name="message" className="h-4 w-4" aria-hidden="true" />
          <span>Message</span>
        </button>
        <button
          type="button"
          className="wk-btn lg"
          data-testid="teammate-adjust-btn"
          onClick={() => ops.adjust(adjustTeammatePrompt(agent))}
        >
          <BotIconMark role="lead" size={18} />
          <span>Ask {chief.name} to adjust</span>
        </button>
      </div>

      <div data-testid="teammate-summary-card" className="wk-card mt-6 w-full overflow-hidden">
        <SummaryRow
          icon="shield-check"
          title="Approvals"
          sub={approvalsSummary(agent, policies)}
          testId="teammate-open-approvals"
          onClick={() => setSub("approvals")}
        />
        <div className="border-t border-[var(--eh-border-subtle)]">
          <SummaryRow
            icon="credit-card"
            title="Monthly limit"
            sub={monthlyLimitSummary(agent)}
            testId="teammate-open-limit"
            onClick={() => {
              setCustom(!isPreset && savedLimit !== null);
              setLimitCents(savedLimit);
              setDraft(savedLimit != null ? String(savedLimit / 100) : "");
              setSub("limit");
            }}
          />
        </div>
      </div>

      <button
        type="button"
        data-testid="teammate-open-advanced"
        onClick={() => setSub("advanced")}
        className="wk-mt mt-3 flex h-11 w-full items-center justify-between rounded-[14px] border border-[var(--eh-border-subtle)] px-4 text-list font-medium hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
      >
        <span className="flex items-center gap-2.5">
          <Icon name="sliders" className="h-4 w-4" aria-hidden="true" />
          <span>Manual &amp; advanced settings</span>
        </span>
        <Icon name="chevron-right" className="wk-ft h-4 w-4" aria-hidden="true" />
      </button>

      <p className="wk-xs wk-ft mt-4 text-center">
        Prefer plain English? Just ask {chief.name} to change how {isMain ? "they work" : `${agent.name} works`}.
      </p>
    </div>
  );
}
