import { useEffect, useMemo, useState } from "react";
import { CastTile, Icon, useToast } from "@/design-system/index.ts";
import { WarmButton, WarmDot, WarmPage } from "@/design-system/warm/Warm.tsx";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { AddTeammatePanel, type AddTab } from "./AddTeammatePanel.tsx";
import {
  DEMO_DESCRIPTION,
  DEMO_DRAFT,
  DEMO_TEAMMATES,
  liveTeammates,
  teammateIdFor,
  type TeammateCardModel,
  type TeammateDraft,
} from "./teammatesModel.ts";
import "./teammates.css";

function TeammateCard({ t, onSetup }: { t: TeammateCardModel; onSetup: () => void }) {
  return (
    <article data-testid={`teammate-card-${t.id}`} aria-label={t.name} className="wk-card tm-card">
      <div className="tm-who">
        <CastTile
          role={t.role}
          size={46}
          radius={14}
          state={t.status.tone === "sun" ? "waiting" : t.status.tone === "ok" ? "working" : "idle"}
        />
        <div className="min-w-0">
          <div className="tm-name">{t.name}</div>
          <div className="tm-line">{t.line}</div>
        </div>
      </div>
      <div className={`tm-status ${t.status.tone}`} data-testid={`teammate-status-${t.id}`}>
        <WarmDot tone={t.status.tone === "quiet" ? "faint" : t.status.tone} />
        <span>{t.status.text}</span>
      </div>
      <div className="tm-foot">
        <span>{t.footer}</span>
        <button type="button" className="wk-lnk" data-testid={`teammate-setup-${t.id}`} onClick={onSetup}>
          Setup
        </button>
      </div>
    </article>
  );
}

/**
 * Teammates (W4.2): who works with you, what each one is doing or waiting on, and adding one: describe it, start from a
 * template, or import it. Setup opens a teammate's own settings; Import opens the Import teammate window.
 */
export function TeammatesPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const demo = useWarmDemo();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const client = useWorkspace((s) => s.getClient());
  const [personas, setPersonas] = useState<Record<string, string>>({});
  const [panelOpen, setPanelOpen] = useState(demo);
  const [tab, setTab] = useState<AddTab>("describe");
  const [description, setDescription] = useState(demo ? DEMO_DESCRIPTION : "");
  const [name, setName] = useState("");
  const [adding, setAdding] = useState(false);
  const [added, setAdded] = useState<TeammateCardModel[]>([]);

  // What each teammate is for, as its own setup describes it.
  useEffect(() => {
    if (demo || !client || connectionMode === "preview") return;
    let alive = true;
    client
      .listAgents()
      .then((agents) => {
        if (alive) setPersonas(Object.fromEntries(agents.filter((a) => a.persona?.trim()).map((a) => [a.id, a.persona!.trim()])));
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [client, connectionMode, demo]);

  const cards = useMemo(() => [...(demo ? DEMO_TEAMMATES : liveTeammates(state, personas)), ...added], [demo, state, personas, added]);

  // The Lead drafts a teammate from a description only in the demo; elsewhere you name the one you described.
  const drafted = demo && description === DEMO_DESCRIPTION;
  const draft: TeammateDraft | null = drafted
    ? DEMO_DRAFT
    : description.trim()
      ? { name: name.trim(), detail: "New teammate", rows: [{ k: "Does", v: description.trim() }] }
      : null;

  const openAdd = (next: AddTab = "describe") => {
    setTab(next);
    setPanelOpen(true);
  };
  const openSetup = (agentId?: string) =>
    store.getState().navigate(agentId ? { kind: "settings", pane: "agents", agentId } : { kind: "settings", pane: "agents" });
  const openImport = (code?: string) => store.getState().openTeammateImport(code);

  const addTeammate = async () => {
    const teammateName = (drafted ? DEMO_DRAFT.name : name).trim();
    const id = teammateIdFor(teammateName);
    if (!id) return;
    const persona = description.trim() || null;
    const reset = () => {
      setDescription("");
      setName("");
      setPanelOpen(false);
    };
    if (!client || connectionMode === "preview") {
      setAdded((prev) => [
        ...prev,
        {
          id,
          name: teammateName,
          role: castRoleFor({ id, name: teammateName }),
          line: drafted ? DEMO_DRAFT.detail : (persona ?? "New teammate"),
          status: { tone: "quiet", text: "Getting to know you" },
          footer: "New",
        },
      ]);
      reset();
      return;
    }
    setAdding(true);
    try {
      const res = await client.createAgent({
        id,
        name: teammateName,
        principal: `agent:${id}`,
        homeSpace: activeSpaceId || 1,
        principalKind: "internal_specialist",
        persona,
        enabled: true,
      });
      reset();
      await store.getState().refreshRoomState();
      pushToast({ title: `${res.agent.name} is on your team`, tone: "success" });
    } catch (err) {
      pushToast({ title: "Could not add the teammate", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setAdding(false);
    }
  };

  return (
    <WarmPage testId="teammates-page" look="w4.2">
      <WarmPageHeader
        icon="users"
        title="Teammates"
        actions={
          <>
            <WarmButton
              size="sm"
              data-testid="teammates-import"
              icon={<Icon name="upload" className="h-4 w-4" aria-hidden="true" />}
              onClick={() => openImport()}
            >
              Import
            </WarmButton>
            <WarmButton
              size="sm"
              data-testid="teammates-new"
              icon={<Icon name="plus" className="h-4 w-4" aria-hidden="true" />}
              onClick={() => openAdd()}
            >
              New teammate
            </WarmButton>
          </>
        }
      />
      <div className="wk-scroll">
        <section className="wk-pg">
          <h1 className="wk-h1">Teammates</h1>
          <p className="wk-sub">Who works with you, what each one knows, and what it may do.</p>
          <div className={panelOpen ? "tm-grid" : "tm-grid solo"}>
            <div className="tm-cards" data-testid="teammates-roster">
              {cards.map((t) => (
                <TeammateCard key={t.id} t={t} onSetup={() => openSetup(t.id === "main" ? undefined : t.id)} />
              ))}
              <button type="button" className="tm-new" data-testid="teammates-new-card" onClick={() => openAdd()}>
                <span>
                  <span className="tm-new-ic">
                    <Icon name="plus" className="h-4 w-4" aria-hidden="true" />
                  </span>
                  <b>New teammate</b>
                  <span>Describe one, pick a template, or import</span>
                </span>
              </button>
            </div>
            {panelOpen && (
              <AddTeammatePanel
                tab={tab}
                onTabChange={setTab}
                description={description}
                onDescriptionChange={setDescription}
                draft={draft}
                drafted={drafted}
                name={name}
                onNameChange={setName}
                adding={adding}
                onAdd={() => {
                  addTeammate().catch(() => undefined);
                }}
                onEditFirst={() => openSetup()}
                onImport={openImport}
                onClose={() => setPanelOpen(false)}
              />
            )}
          </div>
        </section>
      </div>
    </WarmPage>
  );
}
