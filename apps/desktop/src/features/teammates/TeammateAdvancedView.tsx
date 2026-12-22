import { useState } from "react";
import type {
  Agent,
  AgentEscalationPolicy,
  AgentRow,
  AgentVisibilityMode,
  Approver,
  Policy,
  SpaceView,
  TrustedRequester,
} from "@/api/types.ts";
import { Badge, Button, Icon, Input, Select, Textarea } from "@/design-system/index.ts";
import AgentBrainEditor from "@/features/settings/AgentBrainEditor.tsx";
import { buildOrgTree } from "@/features/shell/agentSupervision.ts";
import { PolicySelectRows, type TeammateProfileOps } from "./TeammateProfilePanel.tsx";
import { PERSONAL_SPACE_ID, spaceNameOf, userSpaces } from "./spaceTeammates.ts";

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
  for (const n of nodes) {
    if (n.agent.id === id) return n;
    const hit = findNode(n.children, id);
    if (hit) return hit;
  }
  return null;
}

const row = "flex items-center justify-between gap-2";
const sel = "wk-meta h-8 rounded-md border border-[var(--eh-border)] bg-[var(--eh-surface)] px-2";
const inkFg = { color: "var(--eh-cta-fg)" };

function SimpleListSection({
  title,
  items,
  placeholder,
  extraPlaceholder,
  onAdd,
}: {
  title: string;
  items: readonly { key: string; label: string; onRemove: () => void }[];
  placeholder: string;
  extraPlaceholder?: string;
  onAdd: (a: string, b: string) => void;
}) {
  const [a, setA] = useState("");
  const [b, setB] = useState("");
  const submit = () => {
    if (!a.trim()) return;
    onAdd(a.trim(), b.trim());
    setA("");
    setB("");
  };
  const addBtn = (
    <Button size="sm" variant="secondary" disabled={!a.trim()} onClick={submit}>
      Add
    </Button>
  );
  return (
    <section className="tm-sec">
      <h3 className="text-list font-semibold">{title}</h3>
      {items.map((x) => (
        <div key={x.key} className={`${row} wk-xs`}>
          <span className="truncate font-medium">{x.label}</span>
          <Button size="sm" variant="ghost" onClick={x.onRemove}>
            Remove
          </Button>
        </div>
      ))}
      {extraPlaceholder ? (
        <>
          <Input placeholder={placeholder} value={a} onChange={(e) => setA(e.target.value)} />
          <div className="flex gap-2">
            <Input placeholder={extraPlaceholder} value={b} onChange={(e) => setB(e.target.value)} />
            {addBtn}
          </div>
        </>
      ) : (
        <div className="flex gap-2">
          <Input placeholder={placeholder} value={a} onChange={(e) => setA(e.target.value)} />
          {addBtn}
        </div>
      )}
    </section>
  );
}

export interface TeammateAdvancedViewProps {
  agent: Agent;
  allAgents: readonly AgentRow[];
  policies: readonly Policy[];
  approvers: readonly Approver[];
  requesters: readonly TrustedRequester[];
  spaces: readonly SpaceView[];
  busy?: boolean;
  ops: TeammateProfileOps;
  onBack: () => void;
}

/** Lazy-loaded power-user surface keeping 100% of manual settings off the calm primary teammate profile. */
export default function TeammateAdvancedView(p: TeammateAdvancedViewProps) {
  const { agent, busy = false, ops } = p;
  const isMain = agent.id === "main";
  const savedPersona = agent.persona ?? "";
  const [personaDraft, setPersonaDraft] = useState(savedPersona);
  const spaceLabel = spaceNameOf(agent.homeSpace ?? PERSONAL_SPACE_ID, userSpaces(p.spaces));
  const candidates = findNode(buildOrgTree(p.allAgents), agent.id)?.managerCandidates ?? [];
  const vis: AgentVisibilityMode = agent.visibilityMode ?? "auto";
  const esc: AgentEscalationPolicy = agent.escalationPolicy ?? "one_hop";

  return (
    <div className="flex flex-col gap-4" data-testid="teammate-advanced-view">
      <div className={row}>
        <button type="button" className="wk-xs wk-mt" onClick={p.onBack}>
          ← Back to {agent.name}
        </button>
        <Badge tone="neutral">{agent.id}</Badge>
      </div>

      {!isMain && (
        <section className="tm-sec">
          <h3 className="text-list font-semibold">Instructions</h3>
          <Textarea
            aria-label="System instructions"
            value={personaDraft}
            onChange={(e) => setPersonaDraft(e.target.value)}
            placeholder="System prompt and instructions"
          />
          {personaDraft !== savedPersona && (
            <Button size="sm" variant="primary" style={inkFg} disabled={busy} onClick={() => ops.persona(personaDraft.trim() || null)}>
              Save instructions
            </Button>
          )}
        </section>
      )}

      <section className="tm-sec">
        <h3 className="text-list font-semibold">Space &amp; reporting</h3>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          {!isMain && (
            <Select
              label="Principal kind"
              value={agent.principalKind ?? "internal_specialist"}
              onChange={ops.kind}
              options={[
                { value: "internal_specialist", label: "Internal specialist" },
                { value: "external_principal", label: "External principal", disabled: (agent.homeSpace ?? 1) === 1 },
              ]}
            />
          )}
          <label className="wk-xs wk-mt flex flex-col gap-1">
            Reports to
            <select
              data-testid={`org-reports-to-${agent.id}`}
              disabled={isMain || busy}
              value={agent.reportsTo ?? ""}
              onChange={(e) => ops.sup({ reportsTo: e.target.value || null })}
              className={sel}
            >
              <option value="">Owner (Home)</option>
              {candidates.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          <label className="wk-xs wk-mt flex flex-col gap-1">
            Escalation policy
            <select
              data-testid={`org-escalation-${agent.id}`}
              disabled={busy}
              value={esc}
              onChange={(e) => ops.sup({ escalationPolicy: e.target.value as AgentEscalationPolicy })}
              className={sel}
            >
              {ESC_POLICIES.map(([val, label]) => (
                <option key={val} value={val}>
                  {label}
                </option>
              ))}
            </select>
          </label>
        </div>

        <div className={`${row} flex-wrap`}>
          <div className="flex gap-1" role="group" aria-label={`Visibility for ${agent.name}`}>
            {VIS_MODES.map(([mode, label]) => (
              <Button
                key={mode}
                size="sm"
                variant={vis === mode ? "primary" : "ghost"}
                style={vis === mode ? inkFg : undefined}
                data-testid={`org-vis-${agent.id}-${mode}`}
                disabled={busy || (isMain && mode === "team_drawer")}
                onClick={() => ops.sup({ visibilityMode: mode })}
              >
                {label}
              </Button>
            ))}
          </div>
          <div className="flex gap-1.5">
            {!isMain && (
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                data-testid={`org-toggle-${agent.id}`}
                onClick={() => ops.supAct(agent.enabled ? "pause" : "resume")}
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
                onClick={() => ops.supAct("takeover")}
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
                onClick={() => ops.supAct("resolve")}
              >
                Resolve
              </Button>
            )}
          </div>
        </div>
      </section>

      <section className="tm-sec pt-0">
        <AgentBrainEditor agent={agent} spaceName={spaceLabel} onSaved={ops.brain} />
      </section>

      {!isMain && (
        <section className="tm-sec">
          <h3 className="text-list font-semibold">Individual action rules</h3>
          <PolicySelectRows policies={p.policies} approvers={p.approvers} onSave={ops.policy} />
        </section>
      )}

      <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
        <SimpleListSection
          title="External approvers"
          placeholder="Approver name"
          extraPlaceholder="Webhook URL (optional)"
          items={p.approvers.map((a) => ({ key: a.id, label: a.name, onRemove: () => ops.rmApp(a.id) }))}
          onAdd={ops.addApp}
        />
        <SimpleListSection
          title="Trusted senders"
          placeholder="Trusted sender label"
          items={p.requesters.map((r, i) => ({ key: `${r.requester}-${i}`, label: r.requester, onRemove: () => ops.rmReq(i) }))}
          onAdd={(label) => ops.addReq(label)}
        />
      </div>

      <section className="tm-sec">
        <div className={`${row} wk-xs`}>
          <div className="min-w-0">
            <div className="font-semibold">Principal: {agent.principal}</div>
            <div className="wk-ft">Internal ID: {agent.id}</div>
          </div>
          {!isMain && (
            <Button size="sm" variant="ghost" iconLeft={<Icon name="trash" className="h-3.5 w-3.5" aria-hidden="true" />} onClick={ops.del}>
              Delete teammate
            </Button>
          )}
        </div>
      </section>
    </div>
  );
}
