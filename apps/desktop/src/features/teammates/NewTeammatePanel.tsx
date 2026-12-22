import { useState } from "react";
import type { AgentPrincipalKind, ComputePolicyView, SpaceView } from "@/api/types.ts";
import { Button, CastTile, Icon, Input, Select, Textarea } from "@/design-system/index.ts";
import { PERSONAL_SPACE_ID, newTeammatePrompt, spaceNameOf, userSpaces, type ChiefOfStaff } from "./spaceTeammates.ts";

export interface NewTeammatePanelProps {
  chief: ChiefOfStaff;
  spaces: readonly SpaceView[];
  defaultSpaceId: number;
  policies: readonly ComputePolicyView[];
  busy?: boolean;
  error?: string | null;
  onAskChief: (prompt: string) => void;
  onCreateManual: (input: {
    name: string;
    homeSpace: number;
    principalKind: AgentPrincipalKind;
    policyId?: string;
    persona: string | null;
  }) => void;
  onImport: () => void;
  onClose?: () => void;
}

/** Conversation-first "+ New teammate" flow leading with asking the Chief of Staff, plus quiet manual/import links. */
export function NewTeammatePanel({
  chief,
  spaces,
  defaultSpaceId,
  policies,
  busy = false,
  error,
  onAskChief,
  onCreateManual,
  onImport,
  onClose,
}: NewTeammatePanelProps) {
  const [manual, setManual] = useState(false);
  const [name, setName] = useState("");
  const [homeSpace, setHomeSpace] = useState(String(defaultSpaceId || PERSONAL_SPACE_ID));
  const [principalKind, setPrincipalKind] = useState<AgentPrincipalKind>("internal_specialist");
  const [policyId, setPolicyId] = useState("");
  const [persona, setPersona] = useState("");

  const visibleSpaces = userSpaces(spaces);
  const activeSpaceName = spaceNameOf(manual ? Number(homeSpace) : defaultSpaceId, visibleSpaces);
  const blockedExternal = Number(homeSpace) === PERSONAL_SPACE_ID && principalKind === "external_principal";

  return (
    <section
      data-testid="new-teammate-panel"
      aria-label="New teammate"
      className="flex flex-col gap-5 rounded-[18px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-6"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="text-caption font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
          {manual ? "Set up manually" : "New teammate"}
        </span>
        {onClose && (
          <button
            type="button"
            aria-label="Close"
            onClick={onClose}
            className="grid h-7 w-7 place-items-center rounded-full text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
          >
            <Icon name="x" className="h-4 w-4" aria-hidden="true" />
          </button>
        )}
      </div>

      {!manual ? (
        <div className="flex flex-col items-center gap-4 py-3 text-center">
          <CastTile role="lead" size={56} radius={16} />
          <div className="flex max-w-[340px] flex-col gap-1.5">
            <h2 className="text-page-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Tell {chief.name} who you need</h2>
            <p className="text-meta text-[var(--eh-text-muted)]">
              Describe what they should handle, and {chief.name} will set up their role, approvals, and limits in {activeSpaceName}.
            </p>
          </div>
          <Button
            size="md"
            variant="primary"
            className="w-full max-w-[320px]"
            style={{ color: "var(--eh-cta-fg)" }}
            data-testid="new-teammate-ask-chief"
            iconLeft={<Icon name="message" className="h-4 w-4" aria-hidden="true" />}
            onClick={() => onAskChief(newTeammatePrompt(activeSpaceName))}
          >
            Tell {chief.name} who you need
          </Button>
          <div className="flex items-center gap-2.5 text-caption text-[var(--eh-text-muted)]">
            <button
              type="button"
              data-testid="new-teammate-manual-toggle"
              className="hover:text-[var(--eh-text)]"
              onClick={() => setManual(true)}
            >
              Or set up manually
            </button>
            <span aria-hidden="true">·</span>
            <button type="button" data-testid="new-teammate-import" className="hover:text-[var(--eh-text)]" onClick={onImport}>
              Import
            </button>
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-3">
          <Input label="Name" value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Scout" />
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div data-testid="new-agent-space">
              <Select
                label="Home Space"
                value={homeSpace}
                onChange={setHomeSpace}
                options={
                  visibleSpaces.length > 0
                    ? visibleSpaces.map((s) => ({ value: String(s.id), label: s.id === 1 ? "Personal Space" : s.name }))
                    : [{ value: "1", label: "Personal Space" }]
                }
              />
            </div>
            <div data-testid="new-agent-principal-kind">
              <Select
                label="Principal kind"
                value={principalKind}
                onChange={(v) => setPrincipalKind(v)}
                options={[
                  { value: "internal_specialist", label: "Internal specialist" },
                  { value: "external_principal", label: "External principal" },
                ]}
              />
            </div>
          </div>

          {blockedExternal && (
            <p
              data-testid="external-personal-space-block"
              className="rounded-md border border-[var(--eh-border)] bg-[var(--eh-warn-soft)] px-2.5 py-1.5 text-caption text-[var(--eh-warn)]"
            >
              External-principal agents cannot belong to the Personal Space. Select a Shared or External Space.
            </p>
          )}

          {policies.length > 0 && (
            <Select
              label="Initial compute policy (optional)"
              value={policyId}
              onChange={setPolicyId}
              options={[{ value: "", label: "Space default" }, ...policies.map((p) => ({ value: p.id, label: p.label }))]}
            />
          )}

          <Textarea
            label="Instructions (optional)"
            value={persona}
            onChange={(e) => setPersona(e.target.value)}
            placeholder="What should they handle?"
          />

          {error && (
            <p data-testid="create-agent-error" className="text-caption text-[var(--eh-danger)]">
              {error}
            </p>
          )}

          <div className="flex items-center justify-between pt-1">
            <Button size="sm" variant="ghost" onClick={() => setManual(false)}>
              Back
            </Button>
            <Button
              size="sm"
              variant="primary"
              style={{ color: "var(--eh-cta-fg)" }}
              loading={busy}
              disabled={!name.trim() || blockedExternal}
              onClick={() =>
                onCreateManual({
                  name: name.trim(),
                  homeSpace: Number(homeSpace) || PERSONAL_SPACE_ID,
                  principalKind,
                  ...(policyId ? { policyId } : {}),
                  persona: persona.trim() || null,
                })
              }
            >
              Create
            </Button>
          </div>
        </div>
      )}
    </section>
  );
}
