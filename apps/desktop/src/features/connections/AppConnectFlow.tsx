import { useEffect, useMemo, useRef, useState } from "react";
import type { CatalogEntry, ConnectionView, SpaceView } from "@/api/types.ts";
import { Icon, type IconName, useToast } from "@/design-system/index.ts";
import { WarmButton, WarmPage, WarmSelect } from "@/design-system/warm/Warm.tsx";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { GmailGuideButton } from "./GmailSetupGuide.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AppTile } from "./AppsBrowse.tsx";
import { W7_CONNECT, W7_EXPIRED } from "./appsW7Demo.ts";
import { ConnectFlowDialog } from "./ConnectFlowDialog.tsx";
import { markForConnector } from "./connectorMarks.ts";
import { CATEGORIES, type DirectoryEntry } from "./directory.ts";
import { PERMISSIONS } from "./PermissionRow.tsx";
import { connectPlan, withStubs, type ToolPermission } from "./serverStubs.ts";
import "./apps7.css";

/** One thing the app may do, and what you chose for it. */
interface Ability {
  id: string;
  title: string;
  detail?: string;
  value: ToolPermission;
  fixedCore?: boolean;
}

/** A sign-in that ran out, and what waits on it. */
interface Expired {
  connectionId?: string;
  connector: string;
  app: string;
  at?: string;
  detail: string;
}

const toPermission = (p: string): ToolPermission => (p === "allow" ? "allow" : p === "never" ? "never" : "ask");

function titleOf(id: string): string {
  return id
    .split(/[-_]/)
    .filter(Boolean)
    .map((w) => w.charAt(0).toUpperCase() + w.slice(1))
    .join(" ");
}

/** "your morning brief and “Book the plumber”": what a lapsed sign-in has paused, from the server's impact. */
function expiredFromConnection(c: ConnectionView): Expired {
  const titles = [...(c.impact?.routines ?? []).map((r) => r.label), ...(c.impact?.tasks ?? []).map((t) => `“${t.title}”`)];
  const paused =
    titles.length === 0
      ? "Nothing is paused yet."
      : `${titles.length} ${titles.length === 1 ? "thing is" : "things are"} paused until you do: ${
          titles.length === 1 ? titles[0] : `${titles.slice(0, -1).join(", ")} and ${titles[titles.length - 1]}`
        }. Nothing was lost.`;
  return {
    connectionId: c.id,
    connector: c.connector,
    app: c.label,
    detail: `${c.label} asks you to sign in again from time to time. ${paused}`,
  };
}

/** Tonight at 8 PM, local time: when "Remind me tonight" brings the sign-in back. */
function tonight(): string {
  const d = new Date();
  d.setHours(20, 0, 0, 0);
  if (d.getTime() < Date.now()) d.setDate(d.getDate() + 1);
  return d.toISOString();
}

/** The icon for one line of the app's own consent page. */
function consentIcon(a: Ability, i: number): IconName {
  if (a.value === "ask") return "lock";
  return i === 0 ? "eye" : "zap";
}

/**
 * Apps › an app (W7.2): what it may do (Allow, Ask me, Never), then signing in on the app's own page, step 2 of 3. A
 * sign-in that ran out shows above it with Reconnect. On a live server the abilities are the catalog's action groups and
 * signing in runs the real connect flow; the preview plays it out.
 */
export function AppConnectFlow({ app }: { app: string }) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const demo = useWarmDemo();
  const isLive = Boolean(!isPreview && client);
  const { pushToast } = useToast();
  const key = app.replace(/-/g, "");

  const [catalogEntry, setCatalogEntry] = useState<CatalogEntry | null>(null);
  const [catalogCategory, setCatalogCategory] = useState("");
  const [connections, setConnections] = useState<ConnectionView[]>([]);
  const [spaces, setSpaces] = useState<SpaceView[]>([]);
  const [loaded, setLoaded] = useState(!isLive);
  const [perms, setPerms] = useState<Record<string, ToolPermission>>({});
  const [signedIn, setSignedIn] = useState(false);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [bannerHidden, setBannerHidden] = useState(false);
  const [reconnecting, setReconnecting] = useState(false);
  const firstSelect = useRef<HTMLDivElement | null>(null);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);

  useEffect(() => {
    if (!isLive || !client) return undefined;
    const ctrl = new AbortController();
    Promise.allSettled([
      client.getConnectionsCatalog(undefined, ctrl.signal),
      client.listConnections(undefined, ctrl.signal),
      client.listSpaces(ctrl.signal),
    ])
      .then(([cat, conns, sp]) => {
        if (ctrl.signal.aborted) return;
        if (cat.status === "fulfilled") {
          const entry = cat.value.entries.find((e) => e.id === app || e.id === key || e.id.replace(/-/g, "") === key) ?? null;
          setCatalogEntry(entry);
          setCatalogCategory(cat.value.categories.find((c) => c.id === entry?.category)?.label ?? "");
        }
        if (conns.status === "fulfilled") setConnections(conns.value.connections);
        if (sp.status === "fulfilled") setSpaces(sp.value.spaces);
        setLoaded(true);
      })
      .catch(() => setLoaded(true));
    return () => ctrl.abort();
  }, [app, client, isLive, key]);

  // Preview: the directory's entry (or a plain one), so Connect plays the sample flow.
  const previewEntry = useMemo<DirectoryEntry>(() => {
    const found = withStubs([], true).find((e) => e.id === key || e.id === app);
    return (
      found ?? {
        id: key,
        name: titleOf(app),
        detail: "",
        category: "work",
        state: "available",
        mark: markForConnector(app),
        action: { kind: "ask" },
      }
    );
  }, [app, key]);

  const name = isLive ? (catalogEntry?.title ?? titleOf(app)) : previewEntry.name;
  const mark = isLive ? markForConnector(catalogEntry?.id ?? app, catalogEntry?.kind) : previewEntry.mark;
  const category = isLive
    ? catalogCategory
    : demo && key === "homeassistant"
      ? W7_CONNECT.category
      : (CATEGORIES.find((c) => c.id === previewEntry.category)?.label ?? "");
  const plan = connectPlan(previewEntry);

  const abilities: Ability[] = useMemo(() => {
    if (isLive) {
      return (catalogEntry?.actionGroups ?? []).map((g) => ({
        id: g.id,
        title: g.label,
        value: toPermission(g.defaultPolicy),
        ...(g.fixedCore ? { fixedCore: true } : {}),
      }));
    }
    if (demo && key === "homeassistant") {
      return W7_CONNECT.abilities.map((a) => ({
        id: a.title,
        title: a.title,
        ...("detail" in a ? { detail: a.detail } : {}),
        value: a.value,
      }));
    }
    return plan.abilities.map((a) => ({ id: a.title, title: a.title, ...(a.detail ? { detail: a.detail } : {}), value: a.permission }));
  }, [catalogEntry, demo, isLive, key, plan.abilities]);
  const valueOf = (a: Ability) => perms[a.id] ?? a.value;

  const expired = useMemo<Expired | null>(() => {
    if (demo) return { ...W7_EXPIRED };
    if (!isLive) return null;
    const lapsed = connections.filter((c) => c.auth === "expired" || c.auth === "needs_setup" || Boolean(c.alert?.reauth));
    const mine = lapsed.find((c) => c.connector === app || c.connector === key) ?? lapsed[0];
    return mine ? expiredFromConnection(mine) : null;
  }, [app, connections, demo, isLive, key]);

  const space = isLive
    ? spaces.find((s) => s.id === (activeSpaceId || 1))?.name
    : demo
      ? W7_CONNECT.space.replace(/ space$/, "")
      : undefined;
  const signInHost = isLive ? (catalogEntry?.url ? hostOf(catalogEntry.url) : null) : plan.signInHost;
  const consent = demo && key === "homeassistant" ? W7_CONNECT.consent : null;

  const back = () => store.getState().navigate({ kind: "connections" });

  const reconnect = async () => {
    if (!expired) return;
    if (!isLive || !client || !expired.connectionId) {
      pushToast({ title: `Opening ${expired.app} to sign in again`, tone: "success" });
      setBannerHidden(true);
      return;
    }
    setReconnecting(true);
    try {
      const flow = await client.reauthConnection(expired.connectionId);
      await getDesktopBridge()
        .shell.openExternal(flow.authorizeUrl)
        .catch(() => undefined);
      pushToast({ title: `Sign in to ${expired.app} in your browser`, tone: "success" });
    } catch (err) {
      pushToast({ title: "Couldn't start signing in again", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setReconnecting(false);
    }
  };

  const remindTonight = async () => {
    setBannerHidden(true);
    if (isLive && client && expired?.connectionId) {
      await client.patchConnection(expired.connectionId, { snoozedUntil: tonight() }).catch(() => undefined);
    }
    pushToast({ title: "I'll remind you tonight", tone: "success" });
  };

  const authorize = () => {
    if (isLive || !demo) {
      setDialogOpen(true);
      return;
    }
    setSignedIn(true);
  };

  // Use one consent form for Outlook, including additional mailboxes. The
  // generic app page presents calendar actions before access is selected.
  if (isLive && app === "outlook" && catalogEntry?.id === "outlook") {
    return (
      <WarmPage testId="app-connect-flow" look="w7.2-outlook">
        <WarmPageHeader crumbs={[{ label: "Apps", onClick: back }, { label: "Outlook" }]} />
        <ConnectFlowDialog entry={null} catalogEntry={catalogEntry} spaces={spaces} defaultSpaceId={activeSpaceId || 1} onClose={back} />
      </WarmPage>
    );
  }

  return (
    <WarmPage testId="app-connect-flow" look={`w7.2-${app}`}>
      <WarmPageHeader
        testId="app-connect-header"
        crumbs={[{ label: "Apps", onClick: back, testId: "app-connect-crumb-apps" }, { label: name }]}
      />
      <div className="wk-scroll">
        <div className="a7-pg">
          {expired && !bannerHidden && (
            <div role="status" data-testid="app-connect-expired" className="a7-expired">
              <AppTile mark={markForConnector(expired.connector)} size={40} />
              <div>
                <b>
                  <span className="wk-dot sun" aria-hidden="true" />
                  {expired.app}&apos;s sign-in expired{expired.at ? ` at ${expired.at}` : ""}
                </b>
                <p>{expired.detail}</p>
                {expired.connector === "gmail" && <GmailGuideButton label={expired.app} />}
              </div>
              <WarmButton
                tone="quiet"
                size="sm"
                data-testid="app-connect-remind"
                onClick={() => {
                  remindTonight().catch(() => undefined);
                }}
              >
                Remind me tonight
              </WarmButton>
              <WarmButton
                tone="sun"
                size="sm"
                data-testid="app-connect-reconnect"
                disabled={reconnecting}
                icon={<Icon name="refresh" aria-hidden="true" className="h-3.5 w-3.5" />}
                onClick={() => {
                  reconnect().catch(() => undefined);
                }}
              >
                Reconnect
              </WarmButton>
            </div>
          )}

          <div className="flex items-center gap-4">
            <AppTile mark={mark} size={44} />
            <div className="min-w-0 flex-1">
              <p className="text-meta text-[var(--eh-text-muted)]">{category ? `Apps · ${category}` : "Apps"}</p>
              <h1 className="text-page-title font-semibold tracking-[-0.015em]">Connect {name}</h1>
            </div>
            <div className="a7-steps" data-testid="app-connect-steps">
              <div aria-hidden="true">
                <i className="on" />
                <i className="on" />
                <i className={signedIn ? "on" : undefined} />
              </div>
              <p>
                <span>{signedIn ? "Step 3 of 3 · Connected" : "Step 2 of 3 · Sign in"}</span>
                {space && <span>{/space$/i.test(space) ? space : `${space} space`}</span>}
              </p>
            </div>
          </div>

          {isLive && !loaded ? (
            <p className="text-list text-[var(--eh-text-muted)]">Loading…</p>
          ) : isLive && !catalogEntry ? (
            <p data-testid="app-connect-missing" className="text-list text-[var(--eh-text-muted)]">
              {name} isn&apos;t in the list of apps this server can connect. Add it as an MCP server from Apps › Browse.
            </p>
          ) : (
            <div className="grid grid-cols-2 gap-5">
              <section className="wk-card wk-pad" data-testid="app-connect-abilities">
                <div className="a7-card-h">
                  <span className="a7-num done" aria-hidden="true">
                    <Icon name="check" className="h-2.5 w-2.5" />
                  </span>
                  <b>1 · What it may do</b>
                  <button
                    type="button"
                    className="wk-lnk"
                    onClick={() => firstSelect.current?.querySelector("select")?.focus()}
                    data-testid="app-connect-edit"
                  >
                    Edit
                  </button>
                </div>
                <p className="mt-2 text-meta text-[var(--eh-text-muted)]">
                  Anything set to Ask me waits for your yes in chat, with an amber dot on the teammate.
                </p>
                <div className="mt-2" ref={firstSelect}>
                  {abilities.map((a) => (
                    <div key={a.id} className="wk-rw" data-testid={`app-connect-ability-${a.id}`}>
                      <div className="wk-rw-t">
                        <b>{a.title}</b>
                        {(a.detail || a.fixedCore) && <p>{a.detail ?? "Always waits for your yes"}</p>}
                      </div>
                      <WarmSelect
                        label={`What it may do: ${a.title}`}
                        value={valueOf(a)}
                        options={a.fixedCore ? PERMISSIONS.filter((p) => p.value !== "allow") : PERMISSIONS}
                        onChange={(v) => setPerms((p) => ({ ...p, [a.id]: v }))}
                      />
                    </div>
                  ))}
                </div>
              </section>

              <section className="wk-card wk-pad" data-testid="app-connect-signin">
                <div className="a7-card-h">
                  <span className={signedIn ? "a7-num done" : "a7-num"} aria-hidden="true">
                    {signedIn ? <Icon name="check" className="h-2.5 w-2.5" /> : 2}
                  </span>
                  <b>2 · Sign in on {name}</b>
                  {!signedIn && (
                    <span className="flex items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
                      <Icon name="loader" aria-hidden="true" className="h-3.5 w-3.5 animate-spin motion-reduce:animate-none" />
                      Waiting for your browser
                    </span>
                  )}
                </div>
                <div className="a7-browser mt-3.5" data-brand={key}>
                  <div className="a7-browser-bar">
                    <i />
                    <i />
                    <i />
                    <span className="a7-browser-url">
                      <Icon name="lock" aria-hidden="true" className="h-3 w-3" />
                      {signInHost ? `${signInHost}/auth/authorize` : `${name} sign-in page`}
                    </span>
                  </div>
                  <div className="a7-browser-page">
                    <div className="flex items-center gap-2.5">
                      <AppTile mark={mark} size={30} />
                      <b className="text-body-lg">{name}</b>
                    </div>
                    <p className="mt-3 text-list font-semibold">
                      {demo ? `OpenSecond on ${W7_CONNECT.computer} wants to:` : "OpenSecond wants to:"}
                    </p>
                    <ul className="mt-1">
                      {(consent
                        ? consent.map((c) => ({ icon: c.icon, text: c.text }))
                        : abilities
                            .filter((a) => valueOf(a) !== "never")
                            .map((a, i) => ({
                              icon: consentIcon({ ...a, value: valueOf(a) }, i),
                              text: valueOf(a) === "ask" ? `Ask before it does this: ${a.title.toLowerCase()}` : a.title,
                            }))
                      ).map((c) => (
                        <li key={c.text}>
                          <Icon name={c.icon} aria-hidden="true" className="mt-0.5 h-4 w-4 shrink-0" />
                          {c.text}
                        </li>
                      ))}
                    </ul>
                    <div className="mt-3 flex gap-2">
                      <button type="button" className="a7-browser-btn brand" data-testid="app-connect-authorize" onClick={authorize}>
                        {isLive ? "Open sign-in" : "Authorize"}
                      </button>
                      <button type="button" className="a7-browser-btn ghost" onClick={back}>
                        Cancel
                      </button>
                    </div>
                  </div>
                </div>
                <p className="mt-3 flex items-start gap-2 text-caption text-[var(--eh-text-muted)]">
                  <Icon name="shield-check" aria-hidden="true" className="mt-px h-3.5 w-3.5 shrink-0" />
                  {demo
                    ? `Your ${name} key stays on ${W7_CONNECT.computer}. It never passes through OpenSecond's servers.`
                    : `You sign in on ${name}'s own page. OpenSecond never sees your password.`}
                </p>
              </section>
            </div>
          )}

          <div className="a7-step3" data-testid="app-connect-step3">
            <span className={signedIn ? "a7-num done" : "a7-num off"} aria-hidden="true">
              {signedIn ? <Icon name="check" className="h-2.5 w-2.5" /> : 3}
            </span>
            <span className="flex-1">
              Connected ·{" "}
              {demo && key === "homeassistant"
                ? `I'll tell ${W7_CONNECT.teammate} it can help with the house`
                : `your teammates can use ${name}${space ? ` in ${space}` : ""}`}
            </span>
            <WarmButton tone="quiet" size="sm" onClick={back} data-testid="app-connect-cancel">
              Cancel
            </WarmButton>
            <WarmButton
              size="sm"
              tone={signedIn ? "ink" : "default"}
              disabled={!signedIn}
              style={signedIn ? undefined : { opacity: 0.55 }}
              data-testid="app-connect-finish"
              onClick={() => {
                pushToast({ title: `${name} is connected`, tone: "success" });
                back();
              }}
            >
              Finish
            </WarmButton>
          </div>
        </div>
      </div>
      <ConnectFlowDialog
        entry={!isLive && dialogOpen ? previewEntry : null}
        catalogEntry={isLive && dialogOpen ? catalogEntry : null}
        spaces={spaces}
        defaultSpaceId={activeSpaceId || 1}
        onConnected={() => {
          setSignedIn(true);
          setDialogOpen(false);
        }}
        onClose={() => setDialogOpen(false)}
      />
    </WarmPage>
  );
}

function hostOf(url: string): string | null {
  try {
    return new URL(url).host;
  } catch {
    return null;
  }
}
