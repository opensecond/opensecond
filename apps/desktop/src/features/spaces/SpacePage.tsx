import { Suspense, lazy, useEffect, useMemo, useState, type CSSProperties } from "react";
import type { ConnectionView, SpaceView } from "@/api/types.ts";
import { CastTile, Icon, InitialsTile, TEAMMATE_CAST, useToast } from "@/design-system/index.ts";
import { WarmButton, WarmLabel, WarmPage, WarmSelect, WarmSettingRow, WarmSwitch } from "@/design-system/warm/Warm.tsx";
import { connectionSourceKeys } from "@/features/privacy/intakePrivacy.ts";
import { useIntakePrivacy } from "@/features/privacy/useIntakePrivacy.ts";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useAgentsPluginEnabled, useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AppTile } from "@/features/connections/AppsBrowse.tsx";
import { W7_LOCAL_ONLY, W7_SPACES, type W7SpaceAccount } from "@/features/connections/appsW7Demo.ts";
import { markForConnector } from "@/features/connections/connectorMarks.ts";
import "@/features/connections/apps7.css";

const LazyCreateSpaceDialog = lazy(() => import("@/features/shell/CreateSpaceDialog.tsx").then((m) => ({ default: m.CreateSpaceDialog })));

type Hours = "weekdays" | "always";

interface SpaceModel {
  id: number;
  name: string;
  summary: string;
  accounts: (W7SpaceAccount & { key: string })[];
  belongs: readonly string[];
  hours?: Hours;
  reach: W7SpaceAccount[];
}

const TITLES: Record<string, string> = {
  whatsapp: "WhatsApp",
  imessage: "iMessage",
  gmail: "Gmail",
  slack: "Slack",
  github: "GitHub",
  "google-calendar": "Google Calendar",
  "google-drive": "Google Drive",
};
const titleOf = (id: string) => TITLES[id] ?? id.charAt(0).toUpperCase() + id.slice(1);

function reachOf(c: ConnectionView): string {
  if (c.state === "read_only") return "reads only";
  const allowed = c.groups.filter((g) => g.policy !== "never").map((g) => g.label.toLowerCase());
  return allowed.slice(0, 2).join(", ");
}

/** The bricks under Guard: two rows, the second set half a brick over. */
function Bricks() {
  return (
    <div className="a7-bricks-rows" aria-hidden="true">
      {[0, 1].map((row) => (
        <div key={row} style={row ? { marginLeft: -22 } : undefined}>
          {Array.from({ length: 12 }, (_, i) => (
            <i key={i} />
          ))}
        </div>
      ))}
    </div>
  );
}

/**
 * The privacy wall, standing: what stays on this computer on top, Guard on the wall, then what this space may reach if
 * you allow it. The wide wall (`PrivacyWall`) is the same idea for Settings › Look.
 */
function SpaceWall({
  space,
  others,
  computer,
  local,
  reach,
}: {
  space: string;
  others: readonly string[];
  computer: string;
  local: readonly W7SpaceAccount[];
  reach: readonly W7SpaceAccount[];
}) {
  const agentsRuntime = useAgentsRuntime();
  const guard = TEAMMATE_CAST.guard;
  const vars = {
    "--a7-guard-soft": `color-mix(in srgb, ${guard.disc} 16%, var(--wk-raise))`,
    "--a7-guard-ink": guard.deep,
    "--a7-guard-brick": `color-mix(in srgb, ${guard.disc} 42%, var(--wk-raise))`,
  } as CSSProperties;
  return (
    <section className="wk-card a7-wall pb-5" style={vars} data-testid="space-privacy-wall">
      <div className="px-5 pt-5 pb-3">
        <h2 className="text-header font-semibold tracking-[-0.01em]">Privacy wall</h2>
        <p className="mt-1 text-meta text-[var(--eh-text-muted)]">
          Guard keeps personal messages on {computer}, whatever this space connects.
        </p>
      </div>
      <div className="a7-wall-local" data-testid="space-wall-local">
        <p className="wk-lbl">Stays on your computer</p>
        {local.length === 0 ? (
          <p className="py-2 text-meta text-[var(--eh-text-muted)]">Nothing is kept on this computer only yet.</p>
        ) : (
          local.map((a) => (
            <div key={a.name} className="a7-wall-app">
              <AppTile mark={markForConnector(a.connector)} size={34} />
              <div>
                <b>{a.name}</b>
                <p>{a.detail}</p>
              </div>
            </div>
          ))
        )}
      </div>
      <div className="a7-bricks">
        <Bricks />
        <span className="a7-bricks-guard">
          {agentsRuntime ? (
            <agentsRuntime.TeammateAvatar role="guard" size={54} name="Guard" />
          ) : (
            <CastTile role="guard" size={44} radius={22} name="Guard" decorative={false} />
          )}
        </span>
      </div>
      <div className="px-5 pt-3">
        <p className="wk-lbl mb-1">Can reach {space}, if you allow it</p>
        {reach.length === 0 ? (
          <p className="py-2 text-meta text-[var(--eh-text-muted)]">No apps are connected to {space} yet.</p>
        ) : (
          reach.map((a) => (
            <div key={a.name} className="a7-wall-app">
              <AppTile mark={markForConnector(a.connector)} size={34} />
              <div>
                <b>{a.name}</b>
                <p>{a.detail}</p>
              </div>
            </div>
          ))
        )}
        <p className="mt-2 flex items-start gap-2 text-caption text-[var(--eh-text-muted)]">
          <Icon name="lock" aria-hidden="true" className="mt-px h-3.5 w-3.5 shrink-0" />
          {others.length ? `${others.join(" and ")} never see` : "Other spaces never see"} {space}, and the other way round.
        </p>
      </div>
    </section>
  );
}

/**
 * Apps › Spaces › a space (W7.4): its name, the accounts only it uses, what belongs to it and how it is kept apart,
 * beside the privacy wall. On a live server: the server's spaces and the connections in each; renaming saves at once.
 */
export function SpacePage({ spaceId }: { spaceId?: number }) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const storeSpaces = useWorkspace((s) => s.spaces);
  const demo = useWarmDemo();
  const isLive = Boolean(!isPreview && client);
  const privacy = useIntakePrivacy();
  const { pushToast } = useToast();

  const [spaces, setSpaces] = useState<SpaceView[]>([]);
  const [connections, setConnections] = useState<ConnectionView[]>([]);
  const [draft, setDraft] = useState<string | null>(null);
  const [separate, setSeparate] = useState(true);
  const [hours, setHours] = useState<Hours>("weekdays");
  const [creating, setCreating] = useState(false);

  const liveSpaces = isLive ? spaces : storeSpaces;
  const allSpaces: readonly { id: number; name: string }[] = demo ? W7_SPACES : liveSpaces;
  const currentId =
    spaceId && allSpaces.some((s) => s.id === spaceId)
      ? spaceId
      : demo
        ? (W7_SPACES[0]?.id ?? 2)
        : (allSpaces.find((s) => s.id === activeSpaceId)?.id ?? allSpaces[0]?.id);

  useEffect(() => {
    if (!isLive || !client) return undefined;
    const ctrl = new AbortController();
    client
      .listSpaces(ctrl.signal)
      .then((p) => !ctrl.signal.aborted && setSpaces(p.spaces))
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [client, isLive]);

  useEffect(() => {
    if (!isLive || !client || !currentId) return undefined;
    const ctrl = new AbortController();
    client
      .listConnections({ space: currentId }, ctrl.signal)
      .then((p) => !ctrl.signal.aborted && setConnections(p.connections))
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [client, currentId, isLive]);

  useEffect(() => setDraft(null), [currentId]);

  const model = useMemo<SpaceModel | null>(() => {
    if (demo) {
      const s = W7_SPACES.find((x) => x.id === currentId) ?? W7_SPACES[0];
      return s ? { ...s, accounts: s.accounts.map((a) => ({ ...a, key: a.connector })) } : null;
    }
    const s = liveSpaces.find((x) => x.id === currentId);
    if (!s) return null;
    const apps = connections.filter((c) => c.kind !== "device");
    const accounts = apps.map((c) => ({
      key: c.id,
      connector: c.connector,
      name: c.label || titleOf(c.connector),
      detail: [c.account, reachOf(c)].filter(Boolean).join(" · "),
    }));
    const reach = apps
      .filter((c) => c.kind !== "ai" && (c.state === "connected" || c.state === "read_only"))
      .filter((c) => !privacy.isLocalOnly(connectionSourceKeys(c.connector, c.account)))
      .slice(0, 3)
      .map((c) => ({
        connector: c.connector,
        name: c.account ? `${c.label || titleOf(c.connector)} · ${c.account}` : c.label || titleOf(c.connector),
        detail: "Only what a task needs",
      }));
    const count = `${accounts.length} ${accounts.length === 1 ? "account" : "accounts"}`;
    return {
      id: s.id,
      name: s.name,
      summary: s.description ? `${s.description} · ${count}` : count,
      accounts,
      belongs: [],
      reach,
    };
  }, [connections, currentId, demo, liveSpaces, privacy]);

  const local: readonly W7SpaceAccount[] = demo
    ? W7_LOCAL_ONLY
    : privacy.config.localOnlySources.map((source) => ({
        connector: source,
        name: titleOf(source),
        detail: "Never copied to the cloud",
      }));

  const go = (id: number) => store.getState().navigate({ kind: "space", spaceId: id });
  const toApps = () => store.getState().navigate({ kind: "connections" });

  const saveName = async () => {
    if (!model || draft === null) return;
    const name = draft.trim();
    setDraft(null);
    if (!name || name === model.name || demo) return;
    try {
      const updated = await store.getState().updateSpace(model.id, { name });
      setSpaces((prev) => prev.map((s) => (s.id === updated.id ? updated : s)));
    } catch (err) {
      pushToast({ title: "Couldn't rename the space", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    }
  };

  const name = model ? (draft ?? model.name) : "";
  const agentsEnabled = useAgentsPluginEnabled();
  const agentsRuntime = useAgentsRuntime();
  const allRooms = useWorkspace((s) => s.state?.rooms ?? []);
  const allAgents = useWorkspace((s) => s.state?.agents ?? []);
  const spaceTeammates = useMemo(
    () =>
      model && agentsEnabled && agentsRuntime
        ? allAgents
            .filter((a) => agentsRuntime.resolveAgentSpaceId(a, allRooms) === model.id)
            .sort((a, b) => Number(b.id === "main") - Number(a.id === "main") || a.name.localeCompare(b.name))
        : [],
    [agentsEnabled, agentsRuntime, allAgents, allRooms, model],
  );

  return (
    <WarmPage testId="space-page" look={`w7.4-${spaceId ?? "active"}`}>
      <WarmPageHeader
        testId="space-header"
        crumbs={[
          { label: "Apps", onClick: toApps, testId: "space-crumb-apps" },
          { label: "Spaces", onClick: toApps, testId: "space-crumb-spaces" },
          { label: model?.name ?? "Spaces" },
        ]}
      />
      <div className="wk-scroll">
        <div className="px-8 pt-5 pb-8">
          <div className="mb-5 flex items-center gap-4">
            <div role="tablist" aria-label="Spaces" className="a7-seg" data-testid="space-switcher">
              {allSpaces.map((s) => (
                <button
                  key={s.id}
                  type="button"
                  role="tab"
                  aria-selected={s.id === currentId}
                  data-testid={`space-tab-${s.id}`}
                  onClick={() => go(s.id)}
                >
                  {s.name}
                </button>
              ))}
            </div>
            <p className="flex-1 text-meta text-[var(--eh-text-muted)]">Each space keeps its own accounts, memory and rules.</p>
            <WarmButton
              size="sm"
              data-testid="space-new"
              icon={<Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" />}
              onClick={() => setCreating(true)}
            >
              New space
            </WarmButton>
          </div>

          {!model ? (
            <p className="text-list text-[var(--eh-text-muted)]">No spaces yet.</p>
          ) : (
            <div className="grid grid-cols-[minmax(0,1fr)_400px] items-start gap-6">
              <div>
                <div className="mb-5 flex items-center gap-4">
                  <InitialsTile name={model.name} size={48} radius={14} />
                  <div className="min-w-0 flex-1">
                    <input
                      className="a7-name"
                      aria-label="Space name"
                      data-testid="space-name"
                      value={name}
                      onChange={(e) => setDraft(e.target.value)}
                      onBlur={() => {
                        saveName().catch(() => undefined);
                      }}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") e.currentTarget.blur();
                        if (e.key === "Escape") setDraft(null);
                      }}
                    />
                    <p className="mt-1 text-meta text-[var(--eh-text-muted)]">{model.summary}</p>
                  </div>
                  <WarmButton
                    size="sm"
                    icon={<Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" />}
                    onClick={() => store.getState().navigate({ kind: "connections" })}
                  >
                    Add an account
                  </WarmButton>
                </div>

                {agentsEnabled && agentsRuntime && (
                  <>
                    <div className="mb-2 flex items-baseline justify-between">
                      <WarmLabel>Teammates in this space</WarmLabel>
                      <button
                        type="button"
                        className="wk-lnk text-caption font-semibold"
                        data-testid="space-add-teammate"
                        onClick={() => agentsRuntime.openChiefWithNewTeammateDraft(model.name)}
                      >
                        + New teammate
                      </button>
                    </div>
                    <div className="wk-card wk-rows mb-5" data-testid="space-teammates">
                      {spaceTeammates.length === 0 ? (
                        <p className="py-4 text-list text-[var(--eh-text-muted)]">
                          No teammates in {model.name} yet. Tell your assistant who you need.
                        </p>
                      ) : (
                        spaceTeammates.map((ag) => (
                          <WarmSettingRow
                            key={ag.id}
                            testId={`space-teammate-${ag.id}`}
                            lead={
                              <CastTile
                                role={ag.id === "main" ? "lead" : castRoleFor({ id: ag.id, name: ag.name })}
                                size={32}
                                radius={10}
                                decorative
                              />
                            }
                            title={ag.id === "main" ? `${ag.name} · Main assistant` : ag.name}
                            detail={agentsRuntime.humanRoleSummary(ag, model.name)}
                            control={
                              <button
                                type="button"
                                className="wk-lnk font-semibold"
                                onClick={() => {
                                  const dmId = ag.dmRoomId ?? ag.room;
                                  if (dmId != null) store.getState().selectRoom(dmId);
                                }}
                              >
                                Chat
                              </button>
                            }
                          />
                        ))
                      )}
                    </div>
                  </>
                )}

                <div className="mb-2 flex items-baseline justify-between">
                  <WarmLabel>Accounts in this space</WarmLabel>
                  <WarmLabel as="p">Only used for {model.name}</WarmLabel>
                </div>
                <div className="wk-card wk-rows" data-testid="space-accounts">
                  {model.accounts.length === 0 ? (
                    <p className="py-4 text-list text-[var(--eh-text-muted)]">No accounts in {model.name} yet.</p>
                  ) : (
                    model.accounts.map((a) => (
                      <WarmSettingRow
                        key={a.key}
                        testId={`space-account-${a.key}`}
                        lead={<AppTile mark={markForConnector(a.connector)} size={34} />}
                        title={a.name}
                        detail={a.detail}
                        control={
                          <button
                            type="button"
                            className="wk-lnk font-semibold"
                            onClick={() => store.getState().navigate({ kind: "appConnect", app: a.connector })}
                          >
                            Rules
                          </button>
                        }
                      />
                    ))
                  )}
                </div>

                {model.belongs.length > 0 && (
                  <>
                    <WarmLabel className="mt-6 mb-2.5">What belongs to {model.name}</WarmLabel>
                    <div className="flex flex-wrap gap-2" data-testid="space-belongs">
                      {model.belongs.map((b) => (
                        <span key={b} className="wk-chip">
                          {b}
                        </span>
                      ))}
                      <button type="button" className="wk-chip dash">
                        <Icon name="plus" aria-hidden="true" className="h-3 w-3" />
                        Add
                      </button>
                    </div>
                  </>
                )}

                {demo && (
                  <div className="wk-card wk-rows mt-5">
                    <WarmSettingRow
                      title="Keep it separate"
                      detail={`${model.name} accounts are never used for ${W7_SPACES.filter((s) => s.id !== model.id)
                        .sort((a, b) => a.id - b.id)
                        .map((s) => s.name)
                        .join(" or ")} work`}
                      control={<WarmSwitch label="Keep it separate" checked={separate} onChange={setSeparate} />}
                    />
                    <WarmSettingRow
                      title="Working hours"
                      detail={`Outside them, ${model.name} work waits until morning`}
                      control={
                        <WarmSelect<Hours>
                          label="Working hours"
                          value={hours}
                          options={[
                            { value: "weekdays", label: "Mon–Fri, 9 AM–6 PM" },
                            { value: "always", label: "Any time" },
                          ]}
                          onChange={setHours}
                        />
                      }
                    />
                  </div>
                )}
              </div>
              <SpaceWall
                space={model.name}
                others={allSpaces
                  .filter((x) => x.id !== model.id)
                  .sort((a, b) => a.id - b.id)
                  .map((x) => x.name)}
                computer={demo ? "Studio Mac" : "this computer"}
                local={local}
                reach={model.reach}
              />
            </div>
          )}
        </div>
      </div>
      {creating && (
        <Suspense fallback={null}>
          <LazyCreateSpaceDialog open onOpenChange={(open) => !open && setCreating(false)} />
        </Suspense>
      )}
    </WarmPage>
  );
}
