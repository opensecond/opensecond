import { useState } from "react";
import type {
  Agent,
  AgentEscalationPolicy,
  AgentPrincipalKind,
  AgentRow,
  AgentSupervisionAction,
  AgentVisibilityMode,
  Approver,
  Policy,
  SpaceView,
  TrustedRequester,
} from "@/api/types.ts";
import { Badge, Button, Icon, Input, Select, Textarea } from "@/design-system/index.ts";
import AgentBrainEditor from "@/features/settings/AgentBrainEditor.tsx";
import { buildOrgTree } from "@/features/shell/agentSupervision.ts";
import { CONFIGURABLE_POLICY_KINDS, PERSONAL_SPACE_ID, spaceNameOf, userSpaces } from "./spaceTeammates.ts";

const VIS_MODES: readonly [AgentVisibilityMode, string][] = [
  ["auto", "Auto"],
  ["home_direct", "Home"],
  ["team_drawer", "Drawer"],
];

const ESC_POLICIES: readonly [AgentEscalationPolicy, string][] = [
  ["one_hop", "1-hop (Manager first)"],
  ["direct_owner", "Direct to owner"],
  ["manager_only", "Manager only"],
];

function findNode(nodes: ReturnType<typeof buildOrgTree>, id: string): ReturnType<typeof buildOrgTree>[number] | null {
  for (const node of nodes) {
    if (node.agent.id === id) return node;
    const hit = findNode(node.children, id);
    if (hit) return hit;
  }
  return null;
}

export interface TeammateAdvancedViewProps {
  agent: Agent;
  allAgents: readonly AgentRow[];
  policies: readonly Policy[];
  approvers: readonly Approver[];
  requesters: readonly TrustedRequester[];
  spaces: readonly SpaceView[];
  busy?: boolean;
  onSavePersona: (persona: string | null) => void;
  onChangePrincipalKind: (kind: AgentPrincipalKind) => void;
  onSaveSupervision: (change: {
    reportsTo?: string | null;
    visibilityMode?: AgentVisibilityMode;
    escalationPolicy?: AgentEscalationPolicy;
  }) => void;
  onSupervisionAction: (action: AgentSupervisionAction) => void;
  onSavePolicy: (kind: string, approver: string) => void;
  onAddApprover: (name: string, webhookUrl: string) => void;
  onRemoveApprover: (id: string) => void;
  onAddRequester: (label: string) => void;
  onRemoveRequester: (index: number) => void;
  onBrainSaved: (brain: NonNullable<Agent["brain"]>) => void;
  onDelete: () => void;
  onBack: () => void;
}

/** Lazy-loaded power-user surface keeping 100% of manual settings off the calm primary teammate profile. */
export default function TeammateAdvancedView({
  agent,
  allAgents,
  policies,
  approvers,
  requesters,
  spaces,
  busy = false,
  onSavePersona,
  onChangePrincipalKind,
  onSaveSupervision,
  onSupervisionAction,
  onSavePolicy,
  onAddApprover,
  onRemoveApprover,
  onAddRequester,
  onRemoveRequester,
  onBrainSaved,
  onDelete,
  onBack,
}: TeammateAdvancedViewProps) {
  const isMain = agent.id === "main";
  const savedPersona = agent.persona ?? "";
  const [personaDraft, setPersonaDraft] = useState(savedPersona);
  const [newAppName, setNewAppName] = useState("");
  const [newAppWebhook, setNewAppWebhook] = useState("");
  const [newReq, setNewReq] = useState("");

  const visibleSpaces = userSpaces(spaces);
  const spaceLabel = spaceNameOf(agent.homeSpace ?? PERSONAL_SPACE_ID, visibleSpaces);
  const node = findNode(buildOrgTree(allAgents), agent.id);
  const managerCandidates = node?.managerCandidates ?? [];
  const vis: AgentVisibilityMode = agent.visibilityMode ?? "auto";
  const esc: AgentEscalationPolicy = agent.escalationPolicy ?? "one_hop";
  const approverOpts = [
    { value: "owner", label: "Owner approval" },
    { value: "none", label: "Auto-allow" },
    ...approvers.map((a) => ({ value: a.id, label: `External: ${a.name}` })),
  ];
  const dirty = personaDraft !== savedPersona;

  return (
    <div className="flex flex-col gap-4" data-testid="teammate-advanced-view">
      <div className="flex items-center justify-between gap-2">
        <button
          type="button"
          className="flex items-center gap-1 text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
          onClick={onBack}
        >
          <span aria-hidden="true">←</span>
          <span>Back to {agent.name}</span>
        </button>
        <Badge tone="neutral">{agent.id}</Badge>
      </div>

      {!isMain && (
        <section className="flex flex-col gap-2 rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-4">
          <h3 className="text-list font-semibold text-[var(--eh-text)]">Instructions</h3>
          <Textarea
            aria-label="System instructions"
            value={personaDraft}
            onChange={(e) => setPersonaDraft(e.target.value)}
            placeholder="System prompt and instructions"
          />
          {dirty && (
            <div className="flex justify-end">
              <Button
                size="sm"
                variant="primary"
                style={{ color: "var(--eh-cta-fg)" }}
                disabled={busy}
                onClick={() => onSavePersona(personaDraft.trim() || null)}
              >
                Save instructions
              </Button>
            </div>
          )}
        </section>
      )}

      <section className="flex flex-col gap-3 rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-4">
        <h3 className="text-list font-semibold text-[var(--eh-text)]">Space &amp; reporting</h3>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          {!isMain && (
            <Select
              label="Principal kind"
              value={agent.principalKind ?? "internal_specialist"}
              onChange={(v) => onChangePrincipalKind(v)}
              options={[
                { value: "internal_specialist", label: "Internal specialist" },
                { value: "external_principal", label: "External principal", disabled: (agent.homeSpace ?? 1) === 1 },
              ]}
            />
          )}
          <label className="flex flex-col gap-1 text-caption text-[var(--eh-text-muted)]">
            Reports to
            <select
              data-testid={`org-reports-to-${agent.id}`}
              disabled={isMain || busy}
              value={agent.reportsTo ?? ""}
              onChange={(e) => onSaveSupervision({ reportsTo: e.target.value || null })}
              className="h-8 rounded-md border border-[var(--eh-border)] bg-[var(--eh-surface)] px-2 text-meta text-[var(--eh-text)]"
            >
              <option value="">Owner (Home)</option>
              {managerCandidates.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1 text-caption text-[var(--eh-text-muted)]">
            Escalation policy
            <select
              data-testid={`org-escalation-${agent.id}`}
              disabled={busy}
              value={esc}
              onChange={(e) => onSaveSupervision({ escalationPolicy: e.target.value as AgentEscalationPolicy })}
              className="h-8 rounded-md border border-[var(--eh-border)] bg-[var(--eh-surface)] px-2 text-meta text-[var(--eh-text)]"
            >
              {ESC_POLICIES.map(([val, label]) => (
                <option key={val} value={val}>
                  {label}
                </option>
              ))}
            </select>
          </label>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1" role="group" aria-label={`Visibility for ${agent.name}`}>
            {VIS_MODES.map(([mode, label]) => (
              <Button
                key={mode}
                size="sm"
                variant={vis === mode ? "primary" : "ghost"}
                style={vis === mode ? { color: "var(--eh-cta-fg)" } : undefined}
                data-testid={`org-vis-${agent.id}-${mode}`}
                disabled={busy || (isMain && mode === "team_drawer")}
                onClick={() => onSaveSupervision({ visibilityMode: mode })}
              >
                {label}
              </Button>
            ))}
          </div>
          <div className="flex items-center gap-1.5">
            {!isMain && (
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                data-testid={`org-toggle-${agent.id}`}
                onClick={() => onSupervisionAction(agent.enabled ? "pause" : "resume")}
              >
                {agent.enabled ? "Pause" : "Resume"}
              </Button>
            )}
            {agent.reportsTo && (
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                data-testid={`org-takeover-${agent.id}`}
                onClick={() => onSupervisionAction("takeover")}
              >
                Take over
              </Button>
            )}
            {agent.escalationNote && (
              <Button
                size="sm"
                variant="ghost"
                disabled={busy}
                data-testid={`org-resolve-${agent.id}`}
                onClick={() => onSupervisionAction("resolve")}
              >
                Resolve
              </Button>
            )}
          </div>
        </div>
      </section>

      <section className="rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-4 pb-4">
        <AgentBrainEditor agent={agent} spaceName={spaceLabel} onSaved={onBrainSaved} />
      </section>

      {!isMain && (
        <section className="flex flex-col gap-2 rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-4">
          <h3 className="text-list font-semibold text-[var(--eh-text)]">Individual action rules</h3>
          {CONFIGURABLE_POLICY_KINDS.map((pKind) => {
            const found = policies.find((p) => p.kind === pKind.kind);
            return (
              <div key={pKind.kind} className="flex items-center justify-between gap-3">
                <span className="text-caption text-[var(--eh-text)]">{pKind.label}</span>
                <div className="w-[175px] shrink-0">
                  <Select value={found?.approver ?? "owner"} onChange={(v) => onSavePolicy(pKind.kind, v)} options={approverOpts} />
                </div>
              </div>
            );
          })}
        </section>
      )}

      <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
        <section className="flex flex-col gap-2.5 rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-4">
          <h3 className="text-list font-semibold text-[var(--eh-text)]">External approvers</h3>
          {approvers.map((app) => (
            <div key={app.id} className="flex items-center justify-between gap-2 text-caption">
              <span className="truncate font-medium text-[var(--eh-text)]">{app.name}</span>
              <Button size="sm" variant="ghost" onClick={() => onRemoveApprover(app.id)}>
                Remove
              </Button>
            </div>
          ))}
          <Input placeholder="Approver name" value={newAppName} onChange={(e) => setNewAppName(e.target.value)} />
          <div className="flex gap-2">
            <Input placeholder="Webhook URL (optional)" value={newAppWebhook} onChange={(e) => setNewAppWebhook(e.target.value)} />
            <Button
              size="sm"
              variant="secondary"
              disabled={!newAppName.trim()}
              onClick={() => {
                onAddApprover(newAppName.trim(), newAppWebhook.trim());
                setNewAppName("");
                setNewAppWebhook("");
              }}
            >
              Add
            </Button>
          </div>
        </section>

        <section className="flex flex-col gap-2.5 rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-4">
          <h3 className="text-list font-semibold text-[var(--eh-text)]">Trusted senders</h3>
          {requesters.map((req, idx) => (
            <div key={`${req.requester}-${idx}`} className="flex items-center justify-between gap-2 text-caption">
              <span className="truncate font-medium text-[var(--eh-text)]">{req.requester}</span>
              <Button size="sm" variant="ghost" onClick={() => onRemoveRequester(idx)}>
                Remove
              </Button>
            </div>
          ))}
          <div className="flex gap-2">
            <Input placeholder="Trusted sender label" value={newReq} onChange={(e) => setNewReq(e.target.value)} />
            <Button
              size="sm"
              variant="secondary"
              disabled={!newReq.trim()}
              onClick={() => {
                onAddRequester(newReq.trim());
                setNewReq("");
              }}
            >
              Add
            </Button>
          </div>
        </section>
      </div>

      <section className="flex items-center justify-between gap-3 rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-4 text-caption">
        <div className="min-w-0">
          <div className="font-semibold text-[var(--eh-text)]">Principal: {agent.principal}</div>
          <div className="text-[var(--eh-text-faint)]">Internal ID: {agent.id}</div>
        </div>
        {!isMain && (
          <Button size="sm" variant="ghost" iconLeft={<Icon name="trash" className="h-3.5 w-3.5" aria-hidden="true" />} onClick={onDelete}>
            Delete teammate
          </Button>
        )}
      </section>
    </div>
  );
}
