import { useCallback, useEffect, useMemo, useState } from "react";
import type { ConnectionView, ConnectorRoutingView, ProviderInstance, SpaceView } from "@/api/types.ts";
import { CastTile, Icon, InitialsTile, useToast } from "@/design-system/index.ts";
import { WarmButton, WarmDot, WarmLabel, WarmPage, WarmSelect, WarmSettingRow, WarmSwitch } from "@/design-system/warm/Warm.tsx";
import { loadProviders, patchProviderInstance, useProviders } from "@/features/providers/providersStore.ts";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AppTile } from "./AppsBrowse.tsx";
import { W7_ACCOUNTS } from "./appsW7Demo.ts";
import { markForConnector } from "./connectorMarks.ts";
import { GmailGuideButton } from "./GmailSetupGuide.tsx";
import "./apps7.css";

/** One account of an app, as the Accounts page lists it. */
interface MailAccountModel {
  id: string;
  name: string;
  tag?: string;
  email: string;
  reach: string;
  projects: string;
  actions: number;
}

/** One AI plan account and how much of it is used. */
interface PlanAccountModel {
  id: string;
  name: string;
  plan?: string;
  where: string;
  on: boolean;
  fiveHours?: number;
  week?: number;
  note?: string;
  near?: boolean;
  instance?: ProviderInstance;
}

type Reply = "same" | "default";
type Project = "project" | "default";
type Unsure = "ask" | "default";

const MULTI = ["gmail", "outlook", "google-calendar", "google-drive", "imap", "slack"];
const TITLES: Record<string, string> = {
  gmail: "Gmail",
  outlook: "Outlook",
  "google-calendar": "Google Calendar",
  "google-drive": "Google Drive",
  imap: "Mail",
  slack: "Slack",
};

function reachOf(c: ConnectionView): string {
  if (c.state === "read_only") return "reads only";
  const allowed = c.groups.filter((g) => g.policy !== "never").map((g) => g.label.toLowerCase());
  return allowed.length ? allowed.slice(0, 2).join(", ") : "nothing yet";
}

function resetsAt(iso?: string | null): string | null {
  if (!iso) return null;
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? null : d.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
}

/** A usage bar with its window and percent ("Last 5 hours 82%"). */
function Meter({ label, value }: { label: string; value: number }) {
  return (
    <div className="flex-1">
      <div className="a7-meter">
        <span>{label}</span>
        <b>{value}%</b>
      </div>
      <div className="a7-bar" role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={value}>
        <i style={{ width: `${value}%` }} />
      </div>
    </div>
  );
}

/**
 * Apps › Accounts (W7.3): an app used from several accounts (which is the default, what each may do, and which account
 * a teammate uses when), and the AI plans each space signs in with, with how much of each is used.
 */
export function AppAccountsPage() {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const demo = useWarmDemo();
  const isLive = Boolean(!isPreview && client);
  const { pushToast } = useToast();
  const providers = useProviders({ client: isLive ? client : null, preview: !isLive });

  const [connections, setConnections] = useState<ConnectionView[]>([]);
  const [spaces, setSpaces] = useState<SpaceView[]>([]);
  const [routing, setRouting] = useState<ConnectorRoutingView | null>(null);
  const [demoDefault, setDemoDefault] = useState<string>(W7_ACCOUNTS.gmail[0]?.id ?? "");
  const [demoReply, setDemoReply] = useState<Reply>("same");
  const [demoProject, setDemoProject] = useState<Project>("project");
  const [demoUnsure, setDemoUnsure] = useState<Unsure>("ask");
  const [demoOn, setDemoOn] = useState<Record<string, boolean>>({});
  const [switchNext, setSwitchNext] = useState(true);
  const [pickUp, setPickUp] = useState(true);
  const [asked, setAsked] = useState(false);

  useEffect(() => {
    if (!demo) loadProviders({ client: isLive ? client : null, preview: !isLive });
  }, [client, demo, isLive]);

  const connector = useMemo(() => {
    const counts = new Map<string, number>();
    for (const c of connections) if (MULTI.includes(c.connector)) counts.set(c.connector, (counts.get(c.connector) ?? 0) + 1);
    if ((counts.get("gmail") ?? 0) > 0) return "gmail";
    return [...counts.entries()].sort((a, b) => b[1] - a[1])[0]?.[0] ?? "gmail";
  }, [connections]);

  const refresh = useCallback(async () => {
    if (!isLive || !client) return;
    const [conns, sp] = await Promise.allSettled([client.listConnections(), client.listSpaces()]);
    if (conns.status === "fulfilled") setConnections(conns.value.connections);
    if (sp.status === "fulfilled") setSpaces(sp.value.spaces);
  }, [client, isLive]);

  useEffect(() => {
    refresh().catch(() => undefined);
  }, [refresh]);

  useEffect(() => {
    if (!isLive || !client) return undefined;
    let active = true;
    client
      .getConnectorRouting(connector)
      .then((r) => active && setRouting(r))
      .catch(() => active && setRouting(null));
    return () => {
      active = false;
    };
  }, [client, connector, isLive]);

  const spaceName = (id: number) => spaces.find((s) => s.id === id)?.name;
  const mailConns = connections.filter((c) => c.connector === connector);
  const order = routing?.priorityOrder ?? [];
  const sortedMail = [...mailConns].sort((a, b) => {
    const ia = order.indexOf(a.id);
    const ib = order.indexOf(b.id);
    return (ia === -1 ? 999 : ia) - (ib === -1 ? 999 : ib);
  });
  const defaultId = demo ? demoDefault : (order[0] ?? sortedMail[0]?.id);

  const mail: MailAccountModel[] = demo
    ? W7_ACCOUNTS.gmail.map((a) => ({ ...a }))
    : sortedMail.map((c) => ({
        id: c.id,
        name: c.label,
        email: c.account ?? "",
        reach: reachOf(c),
        projects: c.allSpaces ? "All spaces" : c.spaces.map(spaceName).filter(Boolean).join(", "),
        actions: c.actionsThisWeek,
      }));
  const mailTitle = demo ? "Gmail" : (TITLES[connector] ?? connector);

  const plans: PlanAccountModel[] = demo
    ? W7_ACCOUNTS.claude.map((a) => ({ ...a, on: demoOn[a.id] ?? a.on }))
    : (providers.page?.instances ?? [])
        .filter((i) => i.driver === "claude")
        .sort((a, b) => (a.order ?? 999) - (b.order ?? 999))
        .map((i) => {
          const five = typeof i.used5h === "number" ? Math.round(i.used5h) : undefined;
          const week = typeof i.used7d === "number" ? Math.round(i.used7d) : undefined;
          const reset = resetsAt(i.limitedUntil);
          return {
            id: `${i.device}:${i.id}`,
            name: i.label,
            ...(i.health.authDetail ? { plan: i.health.authDetail } : {}),
            where: `${i.health.auth === "authenticated" ? "Signed in" : "Not signed in"} · ${i.device === "server" ? "on the server" : i.device}`,
            on: i.enabled,
            ...(five !== undefined ? { fiveHours: five } : {}),
            ...(week !== undefined ? { week } : {}),
            ...(reset
              ? { note: `Limited until ${reset}`, near: true }
              : five !== undefined && five >= 75
                ? { note: "Close to the 5-hour limit", near: true }
                : {}),
            instance: i,
          };
        });

  const setDefault = (id: string) => {
    if (demo) return setDemoDefault(id);
    if (!client || !isLive) return;
    const next = [id, ...sortedMail.map((c) => c.id).filter((x) => x !== id)];
    client
      .patchConnectorRouting(connector, { priorityOrder: next })
      .then(setRouting)
      .catch((err: unknown) =>
        pushToast({ title: "Couldn't change the default", description: err instanceof Error ? err.message : undefined, tone: "danger" }),
      );
  };

  const patchRouting = (patch: { replyUsesOriginal?: boolean; whenUnsure?: Unsure }) => {
    if (!client || !isLive) return;
    client
      .patchConnectorRouting(connector, patch)
      .then(setRouting)
      .catch((err: unknown) =>
        pushToast({ title: "Couldn't save that", description: err instanceof Error ? err.message : undefined, tone: "danger" }),
      );
  };

  const togglePlan = (p: PlanAccountModel, on: boolean) => {
    if (demo || !p.instance) return setDemoOn((m) => ({ ...m, [p.id]: on }));
    patchProviderInstance({ client: isLive ? client : null, preview: !isLive }, p.instance, { enabled: on }).catch((err: unknown) =>
      pushToast({ title: "Couldn't change it", description: err instanceof Error ? err.message : undefined, tone: "danger" }),
    );
  };

  const reply: Reply = demo ? demoReply : routing?.replyUsesOriginal === false ? "default" : "same";
  const unsure: Unsure = demo ? demoUnsure : routing?.whenUnsure === "default" ? "default" : "ask";
  const projectDefaults = Object.entries(routing?.projectDefaults ?? {});
  const projectDetail = demo
    ? "Roadmap uses Northstar, family uses Personal"
    : projectDefaults
        .slice(0, 2)
        .map(([project, id]) => `${project} uses ${mailConns.find((c) => c.id === id)?.label ?? id}`)
        .join(", ");
  const addAccount = () => store.getState().navigate({ kind: "appConnect", app: connector });

  return (
    <WarmPage testId="app-accounts-page" look="w7.3">
      <WarmPageHeader
        testId="app-accounts-header"
        crumbs={[
          { label: "Apps", onClick: () => store.getState().navigate({ kind: "connections" }), testId: "app-accounts-crumb-apps" },
          { label: "Accounts" },
        ]}
      />
      <div className="wk-scroll">
        <div className="grid grid-cols-2 items-start gap-6 px-8 pt-5 pb-8">
          <section data-testid="app-accounts-mail">
            <div className="mb-4 flex items-center gap-3">
              <AppTile mark={markForConnector(connector)} size={42} />
              <div className="min-w-0 flex-1">
                <h1 className="text-lead font-semibold tracking-[-0.015em]">{mailTitle}</h1>
                <p className="text-meta text-[var(--eh-text-muted)]">One connection, its own rules for each account</p>
              </div>
              {connector === "gmail" && <GmailGuideButton />}
              <WarmButton size="sm" icon={<Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" />} onClick={addAccount}>
                Add an account
              </WarmButton>
            </div>
            {mail.length === 0 ? (
              <p className="text-list text-[var(--eh-text-muted)]">No {mailTitle} accounts are connected yet.</p>
            ) : (
              <div className="flex flex-col gap-2.5">
                {mail.map((a) => {
                  const isDefault = a.id === defaultId;
                  const tag = isDefault ? "Default" : a.tag !== "Default" ? a.tag : undefined;
                  return (
                    <button
                      key={a.id}
                      type="button"
                      data-testid={`app-accounts-mail-${a.id}`}
                      aria-pressed={isDefault}
                      className={isDefault ? "a7-acct on" : "a7-acct"}
                      onClick={() => setDefault(a.id)}
                    >
                      <InitialsTile name={a.name} size={34} radius={10} />
                      <span className="a7-t">
                        <b className="flex items-center gap-2">
                          {a.name}
                          {tag && <span className="a7-pill">{tag}</span>}
                        </b>
                        <p>{[a.email, a.reach].filter(Boolean).join(" · ")}</p>
                      </span>
                      <span className="a7-acct-side">
                        {a.projects && (
                          <>
                            {a.projects}
                            <br />
                          </>
                        )}
                        {a.actions} actions this week
                      </span>
                    </button>
                  );
                })}
              </div>
            )}
            <button type="button" className="a7-add mt-2.5" onClick={addAccount}>
              <Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" />
              Add another, like a shared family inbox
            </button>

            {(demo || (routing && mail.length > 1)) && (
              <>
                <WarmLabel className="mt-6 mb-2.5">Which account it uses</WarmLabel>
                <div className="wk-card wk-rows" data-testid="app-accounts-routing">
                  <WarmSettingRow
                    title="Replying to an email"
                    detail="From the account the email came to"
                    control={
                      <WarmSelect<Reply>
                        label="Replying to an email"
                        testId="app-accounts-reply"
                        value={reply}
                        options={[
                          { value: "same", label: "Same account" },
                          { value: "default", label: "Default account" },
                        ]}
                        onChange={(v) => (demo ? setDemoReply(v) : patchRouting({ replyUsesOriginal: v === "same" }))}
                      />
                    }
                  />
                  {(demo || projectDefaults.length > 0) && (
                    <WarmSettingRow
                      title="Something new in a project"
                      detail={projectDetail}
                      control={
                        demo ? (
                          <WarmSelect<Project>
                            label="Something new in a project"
                            value={demoProject}
                            options={[
                              { value: "project", label: "Project's account" },
                              { value: "default", label: "Default account" },
                            ]}
                            onChange={setDemoProject}
                          />
                        ) : (
                          <span className="a7-pill">Project&apos;s account</span>
                        )
                      }
                    />
                  )}
                  <WarmSettingRow
                    title="When it isn't sure"
                    detail="Reading uses the default. Sending always asks."
                    control={
                      <WarmSelect<Unsure>
                        label="When it isn't sure"
                        testId="app-accounts-unsure"
                        value={unsure}
                        options={[
                          { value: "ask", label: "Ask me" },
                          { value: "default", label: "Use the default" },
                        ]}
                        onChange={(v) => (demo ? setDemoUnsure(v) : patchRouting({ whenUnsure: v }))}
                      />
                    }
                  />
                </div>
              </>
            )}
          </section>

          <section data-testid="app-accounts-ai">
            <div className="mb-4 flex items-center gap-3">
              <AppTile mark={markForConnector("claude")} size={42} />
              <div className="min-w-0 flex-1">
                <h2 className="text-lead font-semibold tracking-[-0.015em]">Claude</h2>
                <p className="text-meta text-[var(--eh-text-muted)]">
                  {plans.length} {plans.length === 1 ? "account" : "accounts"}
                  {demo ? " · each belongs to one space" : ""}
                </p>
              </div>
              <WarmButton
                size="sm"
                icon={<Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" />}
                onClick={() => store.getState().navigate({ kind: "appConnect", app: "claude" })}
              >
                Add an account
              </WarmButton>
            </div>
            <div className="flex flex-col gap-2.5">
              {plans.map((p) => (
                <div key={p.id} className="a7-use" data-testid={`app-accounts-plan-${p.id}`}>
                  <div className="flex items-center gap-3">
                    <InitialsTile name={p.name} size={34} radius={10} />
                    <div className="a7-t">
                      <b className="flex items-center gap-2">
                        {p.name}
                        {p.plan && <span className="a7-pill">{p.plan}</span>}
                      </b>
                      <p>{p.where}</p>
                    </div>
                    <WarmSwitch label={`Use ${p.name}`} checked={p.on} onChange={(on) => togglePlan(p, on)} />
                  </div>
                  {(p.fiveHours !== undefined || p.week !== undefined) && (
                    <div className="mt-3.5 flex gap-5">
                      {p.fiveHours !== undefined && <Meter label="Last 5 hours" value={p.fiveHours} />}
                      {p.week !== undefined && <Meter label="Last 7 days" value={p.week} />}
                    </div>
                  )}
                  {p.note && <p className="mt-2.5 text-caption text-[var(--eh-text-muted)]">{p.note}</p>}
                </div>
              ))}
              {plans.length === 0 && <p className="text-list text-[var(--eh-text-muted)]">No Claude accounts are signed in yet.</p>}
            </div>

            {demo && (
              <>
                <div className="wk-card wk-rows mt-2.5">
                  <WarmSettingRow
                    title="When one is full, switch to the next"
                    detail="Only inside the same space. Personal never uses Calico."
                    control={<WarmSwitch label="When one is full, switch to the next" checked={switchNext} onChange={setSwitchNext} />}
                  />
                  <WarmSettingRow
                    title="Pick up where it stopped"
                    detail="The next account continues the same conversation"
                    control={<WarmSwitch label="Pick up where it stopped" checked={pickUp} onChange={setPickUp} />}
                  />
                </div>
                {!asked && (
                  <div className="a7-ask mt-2.5" data-testid="app-accounts-ask">
                    <CastTile role="lead" size={34} />
                    <div className="min-w-0 flex-1">
                      <p className="flex items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
                        <b className="text-meta text-[var(--eh-text)]">OpenSecond</b>· in chat · {W7_ACCOUNTS.ask.at}
                        <WarmDot tone="sun" label="Waiting for your yes" />
                      </p>
                      <p className="a7-say mt-0.5">{W7_ACCOUNTS.ask.text}</p>
                      <div className="mt-2.5 flex gap-2">
                        <WarmButton tone="sun" size="sm" onClick={() => setAsked(true)}>
                          {W7_ACCOUNTS.ask.yes}
                        </WarmButton>
                        <WarmButton size="sm" onClick={() => setAsked(true)}>
                          {W7_ACCOUNTS.ask.other}
                        </WarmButton>
                      </div>
                    </div>
                  </div>
                )}
              </>
            )}
          </section>
        </div>
      </div>
    </WarmPage>
  );
}
