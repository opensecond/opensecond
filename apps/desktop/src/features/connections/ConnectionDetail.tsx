import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import type { ConnectionActivity, ConnectionView, DependencyLinkView, GroupPolicy, SpaceView } from "@/api/types.ts";
import { Badge, Button, Icon, LogoTile, cn, useToast } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { GmailGuideButton } from "./GmailSetupGuide.tsx";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { formatAuthLabel, formatDecisionLabel, formatHealthLabel, markForConnector } from "./connectorMarks.ts";
import { CATEGORIES, type DirectoryEntry } from "./directory.ts";
import { LocalOnlyRow, LocalOnlyStatus } from "@/features/privacy/LocalOnly.tsx";
import { PermissionRow } from "./PermissionRow.tsx";
import { attentionDetails, type ToolPermission } from "./serverStubs.ts";
import { SpaceChips } from "@/features/spaces/SpaceChips.tsx";

const FLOW_POLL_MS = 1_500;
const LEDGER_PAGE_SIZE = 20;

function Label({ children, note }: { children: ReactNode; note?: string }) {
  return (
    <div className="mt-7 mb-1 flex items-baseline justify-between text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
      <span>{children}</span>
      {note && <span className="text-caption font-normal tracking-normal normal-case">{note}</span>}
    </div>
  );
}

function toToolPerm(p: GroupPolicy): ToolPermission {
  if (p === "allow") return "allow";
  if (p === "never") return "never";
  return "ask";
}

function formatWhen(iso?: string | null): string {
  if (!iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
}

function tonightIso(): string {
  const d = new Date();
  d.setHours(20, 0, 0, 0);
  if (d.getTime() <= Date.now()) d.setDate(d.getDate() + 1);
  return d.toISOString();
}

export interface ConnectionDetailProps {
  /** Preview / legacy entry. */
  entry?: DirectoryEntry;
  /** Multi-account preview drill-down entry (C2). */
  previewAccount?: {
    id: string;
    label: string;
    email: string;
    tag?: string;
    paused: boolean;
    readOnly: boolean;
    connectedSince: string;
    lastCheck: string;
    actionsThisWeek: number;
    sentWithoutAsking: number;
    usedBy: readonly string[];
    rules: readonly { id: string; title: string; detail?: string; policy: GroupPolicy; fixedCore?: boolean }[];
    recentActivity: readonly { id: number; title: string; detail: string; when: string }[];
  };
  /** Parent multi-account connector breadcrumb (`Apps · <App> · <Account> account`). */
  parentConnector?: { connector: string; title: string };
  /** Live connection id (`gmail:work`, `mcp:linear`, `chrome:1`, `hands`). */
  connectionId?: string;
  /** Initial snapshot from the composite connections list while detail loads. */
  initialConnection?: ConnectionView;
  spaces?: readonly SpaceView[];
  onBack: () => void;
  backLabel?: string;
  onBackToApps?: () => void;
  onSignIn: () => void;
  /** Opens this connection's full setup, when it has one. */
  onSettings?: () => void;
  onUpdated?: () => void;
  onDeleted?: () => void;
  onPreviewUpdate?: (update: { paused?: boolean; rule?: { id: string; policy: GroupPolicy } }) => void;
  onPreviewDisconnect?: () => void;
}

/**
 * One connection's detail view. In live mode, talks directly to `/api/connections/{id}`,
 * `/activity`, `/dependencies`, `/reauth`, pause/resume, Space assignment, capability policy
 * toggles, and disconnect. Preview mode preserves the sample layout.
 */
export function ConnectionDetail({
  entry,
  previewAccount,
  parentConnector,
  connectionId,
  initialConnection,
  spaces = [],
  onBack,
  backLabel = "Apps",
  onBackToApps,
  onSignIn,
  onSettings,
  onUpdated,
  onDeleted,
  onPreviewUpdate,
  onPreviewDisconnect,
}: ConnectionDetailProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const isLive = Boolean(!isPreview && client && connectionId);

  const [conn, setConn] = useState<ConnectionView | null>(initialConnection ?? null);
  const [activity, setActivity] = useState<ConnectionActivity[]>([]);
  const [activityHasMore, setActivityHasMore] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [dependencies, setDependencies] = useState<DependencyLinkView[]>([]);
  const [loadingLive, setLoadingLive] = useState(isLive && !initialConnection);
  const [savingKey, setSavingKey] = useState<string | null>(null);
  const [reauthFlowId, setReauthFlowId] = useState<string | null>(null);
  const [reauthUrl, setReauthUrl] = useState<string | null>(null);
  const [reauthPollTick, setReauthPollTick] = useState(0);
  const [confirmDisconnect, setConfirmDisconnect] = useState(false);
  const [previewPerms, setPreviewPerms] = useState<Record<string, ToolPermission>>({});
  const initialConnectionRef = useRef(initialConnection);
  initialConnectionRef.current = initialConnection;

  const loadLive = useCallback(async () => {
    if (!isLive || !client || !connectionId) return;
    const [detailRes, activityRes, depRes] = await Promise.allSettled([
      client.getConnection(connectionId),
      client.getConnectionActivity(connectionId),
      client.getConnectionDependencies(connectionId),
    ]);
    if (detailRes.status === "fulfilled") setConn(detailRes.value);
    if (activityRes.status === "fulfilled") {
      const rows = Array.isArray(activityRes.value?.rows) ? activityRes.value.rows : [];
      setActivity(rows);
      setActivityHasMore(rows.length >= LEDGER_PAGE_SIZE);
    }
    if (depRes.status === "fulfilled") {
      setDependencies(Array.isArray(depRes.value?.links) ? depRes.value.links : []);
    }
    setLoadingLive(false);
  }, [client, connectionId, isLive]);

  useEffect(() => {
    setConn(initialConnectionRef.current ?? null);
    setConfirmDisconnect(false);
    setReauthFlowId(null);
    setReauthUrl(null);
    setReauthPollTick(0);
    loadLive().catch(() => undefined);
  }, [connectionId, loadLive]);

  // Poll active re-auth flow until completed / failed / expired.
  useEffect(() => {
    if (!isLive || !client || !reauthFlowId) return undefined;
    let active = true;
    const timer = window.setTimeout(() => {
      client
        .getConnectionFlow(reauthFlowId)
        .then(async (flow) => {
          if (!active) return;
          if (flow.state === "completed") {
            setReauthFlowId(null);
            setReauthUrl(null);
            pushToast({ title: "Signed in again", tone: "success" });
            await loadLive();
            onUpdated?.();
          } else if (flow.state === "failed" || flow.state === "expired") {
            setReauthFlowId(null);
            setReauthUrl(null);
            pushToast({ title: "Sign-in did not complete", description: flow.error ?? undefined, tone: "danger" });
          } else {
            setReauthPollTick((t) => t + 1);
          }
        })
        .catch(() => {
          if (active) setReauthPollTick((t) => t + 1);
        });
    }, FLOW_POLL_MS);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [client, isLive, loadLive, onUpdated, pushToast, reauthFlowId, reauthPollTick]);

  const applyPatch = async (key: string, patch: Parameters<NonNullable<typeof client>["patchConnection"]>[1], successTitle?: string) => {
    if (!client || !connectionId) return;
    setSavingKey(key);
    try {
      const updated = await client.patchConnection(connectionId, patch);
      setConn(updated);
      if (successTitle) pushToast({ title: successTitle, tone: "success" });
      onUpdated?.();
    } catch (err) {
      pushToast({
        title: "Could not update connection",
        description: err instanceof Error ? err.message : "Request failed",
        tone: "danger",
      });
    } finally {
      setSavingKey(null);
    }
  };

  const handleReauth = async () => {
    if (!isLive || !client || !connectionId) {
      onSignIn();
      return;
    }
    setSavingKey("reauth");
    try {
      const flow = await client.reauthConnection(connectionId);
      setReauthFlowId(flow.flowId);
      setReauthUrl(flow.authorizeUrl);
      getDesktopBridge()
        .shell.openExternal(flow.authorizeUrl)
        .catch(() => undefined);
    } catch {
      // Fallback to Settings/sign-in handler when server returns 409 (managed elsewhere).
      onSignIn();
    } finally {
      setSavingKey(null);
    }
  };

  const handleDisconnect = async () => {
    if (!client || !connectionId) return;
    setSavingKey("disconnect");
    try {
      await client.deleteConnection(connectionId);
      pushToast({ title: `${conn?.label ?? connectionId} disconnected`, tone: "success" });
      onDeleted?.();
      onBack();
    } catch (err) {
      pushToast({
        title: "Could not disconnect",
        description: err instanceof Error ? err.message : "This connection is managed in Settings.",
        tone: "danger",
      });
      setConfirmDisconnect(false);
    } finally {
      setSavingKey(null);
    }
  };

  const loadOlderActivity = async () => {
    if (!client || !connectionId || activity.length === 0) return;
    const before = activity[activity.length - 1]!.id;
    setLoadingOlder(true);
    try {
      const page = await client.getConnectionActivity(connectionId, { before });
      const rows = Array.isArray(page?.rows) ? page.rows : [];
      setActivity((prev) => [...prev, ...rows]);
      setActivityHasMore(rows.length >= LEDGER_PAGE_SIZE);
    } catch (err) {
      pushToast({ title: "Could not load older activity", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setLoadingOlder(false);
    }
  };

  const toggleSpace = (spaceId: number) => {
    if (!conn) return;
    const current = conn.allSpaces ? spaces.map((s) => s.id) : conn.spaces;
    const next = current.includes(spaceId) ? current.filter((id) => id !== spaceId) : [...current, spaceId];
    if (next.length === 0) {
      pushToast({ title: "Keep at least one Space assigned", tone: "warn" });
      return;
    }
    applyPatch("spaces", { spaces: next, allSpaces: false }).catch(() => undefined);
  };

  const remindPreview = () =>
    store
      .getState()
      .sendPrompt(1, `Remind me tonight at 8 PM to sign in to ${entry?.name ?? "this connection"} again.`)
      .then(() => pushToast({ title: "Your assistant will remind you tonight", tone: "success" }))
      .catch(() => undefined);

  // Resolve display fields across live and preview modes.
  const isMail =
    (isLive && (conn?.connector === "gmail" || conn?.connector === "outlook" || conn?.connector === "imap")) ||
    parentConnector?.connector === "gmail" ||
    parentConnector?.connector === "outlook" ||
    parentConnector?.connector === "imap";
  const title = isLive ? (conn?.label ?? connectionId ?? "Connection") : (previewAccount?.label ?? entry?.name ?? "Connection");
  const mark =
    isLive && conn
      ? markForConnector(conn.connector, conn.kind)
      : parentConnector
        ? markForConnector(parentConnector.connector, "app")
        : (entry?.mark ?? { icon: "plug" as const });
  const broken = isLive ? conn?.state === "needs_you" : previewAccount ? false : entry?.state === "attention";
  const paused = isLive ? conn?.state === "paused" : previewAccount ? previewAccount.paused : entry?.state === "paused";
  const readOnly = isLive ? conn?.state === "read_only" : previewAccount ? previewAccount.readOnly : Boolean(entry?.readOnly);
  const signInIssue = isLive
    ? conn?.auth === "expired" || conn?.auth === "needs_setup" || /auth|sign|token|expired|login/i.test(conn?.health?.lastError ?? "")
    : /auth|sign|token|expired|login/i.test(entry?.problem ?? "");
  const subtitle = isLive
    ? broken
      ? (conn?.alert?.title ?? conn?.health?.lastError ?? "Needs attention")
      : conn?.account || conn?.connector || ""
    : previewAccount
      ? `${previewAccount.email} · ${previewAccount.connectedSince} · checked ${previewAccount.lastCheck}`
      : broken
        ? entry?.problem
        : entry?.detail;
  const category = isLive ? conn?.kind : CATEGORIES.find((c) => c.id === entry?.category)?.label;
  const canDisconnect =
    Boolean(previewAccount && onPreviewDisconnect) || Boolean(isLive && conn && !conn.legacy && conn.kind !== "ai" && conn.id !== "hands");
  const morePreview = !isLive && !previewAccount ? attentionDetails(isPreview) : null;
  // The app as the server's local-only list names it; AI engines and this computer's own hands bring nothing in.
  const privacySource = isLive
    ? conn && conn.kind !== "ai" && conn.id !== "hands"
      ? conn.connector
      : null
    : (parentConnector?.connector ?? entry?.id ?? null);

  const statusPill = broken ? (
    <span className="rounded-full bg-[var(--eh-text)] px-2.5 py-0.5 text-caption font-semibold tracking-normal text-[var(--eh-bg)]">
      Needs you
    </span>
  ) : (
    <span className="flex items-center gap-1.5 text-caption font-normal tracking-normal text-[var(--eh-text-muted)]">
      <span
        className={cn(
          "h-1.5 w-1.5 rounded-full",
          paused ? "bg-[var(--eh-text-faint)]" : conn?.state === "asleep" ? "bg-[var(--eh-border-heavy)]" : "bg-[var(--eh-success)]",
        )}
      />
      {paused ? "Paused" : readOnly ? "Read only" : conn?.state === "asleep" ? "Asleep" : "Connected"}
    </span>
  );

  const sidebarRows: readonly (readonly [string, string])[] =
    isLive && conn
      ? [
          ["Health", formatHealthLabel(conn.health?.status)],
          ["Sign-in", formatAuthLabel(conn.auth)],
          ["Actions this week", String(conn.actionsThisWeek)],
          ...(conn.health?.lastOkAt ? [["Last worked", formatWhen(conn.health.lastOkAt)] as const] : []),
          ...(conn.health?.consecutiveFailures ? [["Failures in a row", String(conn.health.consecutiveFailures)] as const] : []),
          ...(conn.health?.nextRetryAt ? [["Next retry", formatWhen(conn.health.nextRetryAt)] as const] : []),
          ...(conn.dependents
            ? [
                [
                  "Dependents",
                  `${conn.dependents.tasks} tasks · ${conn.dependents.steps} steps · ${conn.dependents.routines} routines`,
                ] as const,
              ]
            : []),
        ]
      : previewAccount
        ? [
            ["Health", previewAccount.paused ? "Paused by you" : "Working"] as const,
            ["Last check", previewAccount.lastCheck] as const,
            ["Actions this week", String(previewAccount.actionsThisWeek)] as const,
            ["Sent without asking", String(previewAccount.sentWithoutAsking)] as const,
          ]
        : broken
          ? [["Health", signInIssue ? "Sign-in expired" : "Not working"] as const, ...(morePreview?.status ?? [])]
          : [["Health", paused ? "Paused by you" : "Working"] as const];

  const usedByChips = isLive
    ? Array.from(
        new Set([
          ...(conn?.impact?.tasks.map((t) => t.title) ?? []),
          ...(conn?.impact?.routines.map((r) => r.label) ?? []),
          ...(conn?.spaces.map((sid) => spaces.find((s) => s.id === sid)?.name).filter((n): n is string => Boolean(n)) ?? []),
        ]),
      )
    : (previewAccount?.usedBy ?? []);

  const impact = isLive ? conn?.impact : null;
  const hasImpact = Boolean(impact && (impact.tasks.length > 0 || impact.steps.length > 0 || impact.routines.length > 0));

  return (
    <div data-testid="connection-detail" className="flex h-full min-h-0 flex-col bg-[var(--eh-bg)] text-[var(--eh-text)]">
      <header className="flex items-center gap-4 border-b border-[var(--eh-border-subtle)] px-8 pt-[22px] pb-5">
        <LogoTile src={mark.logo} mono={mark.mono} size="lg" className="h-[52px] w-[52px]">
          <Icon name={mark.icon ?? "plug"} className="h-[22px] w-[22px]" />
        </LogoTile>
        <div className="min-w-0 flex-1">
          <p className="mb-1.5 text-caption text-[var(--eh-text-faint)]">
            <button
              type="button"
              data-testid="connection-detail-back"
              className="hover:text-[var(--eh-text)]"
              onClick={parentConnector && onBackToApps ? onBackToApps : onBack}
            >
              {backLabel}
            </button>
            {parentConnector ? (
              <>
                {" · "}
                <button
                  type="button"
                  data-testid="connection-detail-back-connector"
                  className="hover:text-[var(--eh-text)]"
                  onClick={onBack}
                >
                  {parentConnector.title}
                </button>
                {` · ${title} account`}
              </>
            ) : (
              category && ` · ${category}`
            )}
          </p>
          <h1 className="flex flex-wrap items-center gap-3 text-screen-title font-semibold tracking-[-0.02em]">
            {title}
            {statusPill}
          </h1>
          {subtitle && <p className="mt-1 truncate text-list text-[var(--eh-text-muted)]">{subtitle}</p>}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {conn?.connector === "gmail" && <GmailGuideButton label={title} />}
          {(isLive && conn) || (previewAccount && onPreviewUpdate) ? (
            <Button
              variant="secondary"
              size="lg"
              data-testid="connection-detail-pause-toggle"
              loading={savingKey === "pause"}
              onClick={() => {
                if (previewAccount && onPreviewUpdate) {
                  onPreviewUpdate({ paused: !paused });
                  pushToast({ title: paused ? "Connection resumed" : "Connection paused", tone: "success" });
                } else {
                  applyPatch("pause", { paused: !paused }, paused ? "Connection resumed" : "Connection paused").catch(() => undefined);
                }
              }}
            >
              {paused ? "Resume" : "Pause"}
            </Button>
          ) : null}
          {broken && !isLive ? (
            <Button variant="ghost" size="lg" onClick={onSignIn}>
              Disconnect
            </Button>
          ) : (
            <>
              {onSettings && (
                <Button variant="secondary" size="lg" data-testid="connection-detail-settings" onClick={onSettings}>
                  Settings
                </Button>
              )}
              {canDisconnect && !confirmDisconnect && (
                <Button variant="ghost" size="lg" data-testid="connection-detail-disconnect" onClick={() => setConfirmDisconnect(true)}>
                  Disconnect
                </Button>
              )}
              {canDisconnect && confirmDisconnect && (
                <div className="flex items-center gap-1.5">
                  <Button
                    variant="primary"
                    size="lg"
                    data-testid="connection-detail-disconnect-confirm"
                    loading={savingKey === "disconnect"}
                    onClick={() => {
                      if (previewAccount && onPreviewDisconnect) {
                        onPreviewDisconnect();
                        pushToast({ title: `${previewAccount.label} disconnected`, tone: "success" });
                        onBack();
                      } else {
                        handleDisconnect().catch(() => undefined);
                      }
                    }}
                  >
                    Confirm
                  </Button>
                  <Button variant="ghost" size="lg" onClick={() => setConfirmDisconnect(false)}>
                    Cancel
                  </Button>
                </div>
              )}
            </>
          )}
        </div>
      </header>

      <div className="flex min-h-0 flex-1">
        <div className="min-h-0 max-w-[820px] flex-1 overflow-y-auto px-10 py-6">
          {loadingLive && !conn && (
            <div className="flex items-center gap-2 py-8 text-list text-[var(--eh-text-muted)]">
              <Icon name="loader" className="h-4 w-4 animate-spin" />
              Loading connection details…
            </div>
          )}

          {paused && isLive && conn && (
            <div
              data-testid="connection-detail-paused-banner"
              className="mb-5 flex flex-wrap items-center justify-between gap-3 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-4"
            >
              <div>
                <h2 className="text-list font-semibold">Paused{conn.paused?.by ? ` by ${conn.paused.by}` : ""}</h2>
                <p className="mt-0.5 text-caption text-[var(--eh-text-muted)]">
                  {conn.paused?.at ? `Paused ${formatWhen(conn.paused.at)}. ` : ""}New actions wait until you resume this connection.
                </p>
              </div>
              <Button
                variant="primary"
                size="md"
                data-testid="connection-detail-resume"
                loading={savingKey === "pause"}
                onClick={() => {
                  applyPatch("pause", { paused: false }, "Connection resumed").catch(() => undefined);
                }}
              >
                Resume connection
              </Button>
            </div>
          )}

          {broken && (
            <div className="rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-[22px]">
              <h2 className="text-lead font-semibold tracking-[-0.01em]">{signInIssue ? "The sign-in expired" : "It stopped working"}</h2>
              <p className="mt-1.5 text-list leading-[1.6] text-[var(--eh-text-muted)]">
                {signInIssue
                  ? `${title} asks you to sign in again from time to time. Until you do, your assistant can't use it.`
                  : `Your assistant can't reach ${title} right now. Until it's fixed, anything that needs it waits.`}
              </p>
              <div className="mt-[18px] flex flex-wrap gap-2.5">
                <Button
                  variant="primary"
                  size="lg"
                  data-testid="connection-detail-signin"
                  loading={savingKey === "reauth"}
                  onClick={() => {
                    handleReauth().catch(() => undefined);
                  }}
                >
                  {reauthFlowId ? "Waiting for sign-in…" : signInIssue ? "Sign in again" : "Fix it"}
                </Button>
                {reauthUrl && (
                  <Button
                    variant="secondary"
                    size="lg"
                    onClick={() => {
                      getDesktopBridge()
                        .shell.openExternal(reauthUrl)
                        .catch(() => undefined);
                    }}
                  >
                    Open sign-in page
                  </Button>
                )}
                {isLive && conn ? (
                  <Button
                    variant="secondary"
                    size="lg"
                    data-testid="connection-detail-snooze"
                    loading={savingKey === "snooze"}
                    onClick={() => {
                      applyPatch(
                        "snooze",
                        { snoozedUntil: conn.snoozedUntil ? "" : tonightIso() },
                        conn.snoozedUntil ? "Snooze cleared" : "Snoozed until tonight",
                      ).catch(() => undefined);
                    }}
                  >
                    {conn.snoozedUntil ? "Clear snooze" : "Remind me tonight"}
                  </Button>
                ) : (
                  <Button
                    variant="secondary"
                    size="lg"
                    onClick={() => {
                      remindPreview().catch(() => undefined);
                    }}
                  >
                    Remind me tonight
                  </Button>
                )}
              </div>
              <p className="mt-3.5 border-t border-[var(--eh-border-subtle)] pt-3.5 text-caption leading-[1.6] text-[var(--eh-text-faint)]">
                Nothing was lost. Your settings and Spaces stay the same after you sign in.
              </p>
            </div>
          )}

          {privacySource && (
            <>
              <Label note="Your choice, any time">Where it's handled</Label>
              <LocalOnlyRow
                sourceKey={privacySource}
                title="Local only"
                testId="connection-detail-local-only"
                className="border-t border-[var(--eh-border-subtle)]"
                onNote={`${title} stays on your computer. Your teammates read it here and never send it to cloud AI.`}
                offNote={`Your teammates can use ${title} with any AI you've connected. Turn this on to keep it on this computer.`}
              />
              <LocalOnlyStatus className="pb-2" />
            </>
          )}

          {isLive && conn && (
            <>
              {hasImpact && impact && (
                <>
                  <Label note={`${impact.tasks.length} tasks · ${impact.steps.length} steps · ${impact.routines.length} routines`}>
                    Waiting on this
                  </Label>
                  <div
                    data-testid="connection-detail-impact"
                    className="divide-y divide-[var(--eh-border-subtle)] border-t border-[var(--eh-border-subtle)]"
                  >
                    {impact.tasks.map((task) => (
                      <button
                        key={`t-${task.id}`}
                        type="button"
                        onClick={() => openThreadInPane(store, { kind: "task", taskId: task.id })}
                        className="flex w-full items-center gap-3 py-3 text-left hover:bg-[var(--eh-surface-raised)]/50"
                      >
                        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                          <span className="truncate text-body-lg">
                            <span className="mr-2 font-mono text-caption text-[var(--eh-text-faint)]">{task.key}</span>
                            {task.title}
                          </span>
                          <span className="text-caption text-[var(--eh-text-faint)]">Task · {task.status}</span>
                        </span>
                        <Icon name="chevron-right" className="h-4 w-4 text-[var(--eh-text-faint)]" />
                      </button>
                    ))}
                    {impact.steps.map((step) => (
                      <button
                        key={`s-${step.task}-${step.step}`}
                        type="button"
                        onClick={() => openThreadInPane(store, { kind: "task", taskId: step.task })}
                        className="flex w-full items-center gap-3 py-3 text-left hover:bg-[var(--eh-surface-raised)]/50"
                      >
                        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                          <span className="truncate text-body-lg">{step.title}</span>
                          <span className="text-caption text-[var(--eh-text-faint)]">Plan step · {step.state}</span>
                        </span>
                        {step.blocked && <Badge tone="warn">Blocked</Badge>}
                      </button>
                    ))}
                    {impact.routines.map((routine) => (
                      <div key={`r-${routine.id}`} className="flex items-center gap-3 py-3">
                        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                          <span className="text-body-lg">{routine.label}</span>
                          <span className="text-caption text-[var(--eh-text-faint)]">{routine.line}</span>
                        </span>
                        <span className="text-caption text-[var(--eh-text-faint)]">{routine.capability}</span>
                      </div>
                    ))}
                  </div>
                </>
              )}

              {spaces.length > 0 && (
                <>
                  <Label note="Where this connection can be used">Spaces</Label>
                  <SpaceChips
                    className="border-t border-[var(--eh-border-subtle)] pt-3"
                    testId="connection-detail-spaces"
                    chipTestIdPrefix="connection-space"
                    spaces={spaces}
                    selected={conn.spaces}
                    disabled={savingKey === "spaces"}
                    onToggle={toggleSpace}
                    allSpaces={{
                      active: Boolean(conn.allSpaces),
                      onSelect: () => {
                        applyPatch("spaces", { allSpaces: true }).catch(() => undefined);
                      },
                    }}
                  />
                </>
              )}

              <Label note="Ask me sends it to Needs you first">What your assistant may do</Label>
              {conn.groups.length === 0 ? (
                <p className="border-t border-[var(--eh-border-subtle)] py-3 text-caption text-[var(--eh-text-faint)]">
                  No separate action groups are declared for this connection.
                </p>
              ) : (
                conn.groups.map((g, i) => (
                  <PermissionRow
                    key={g.id}
                    testId={`permission-group-${g.id}`}
                    first={i === 0}
                    title={g.label}
                    fixedCore={g.fixedCore}
                    disabled={savingKey === `group:${g.id}`}
                    value={toToolPerm(g.policy)}
                    onChange={(v) => {
                      applyPatch(`group:${g.id}`, { groups: { [g.id]: v } }).catch(() => undefined);
                    }}
                  />
                ))
              )}

              {conn.discovery && (
                <>
                  <Label note={conn.discovery.summary}>Upstream resources</Label>
                  <div className="divide-y divide-[var(--eh-border-subtle)] border-t border-[var(--eh-border-subtle)]">
                    {(conn.discovery.items ?? []).map((item) => (
                      <div key={`${item.kind}-${item.id}`} className="flex items-center justify-between gap-3 py-2.5 text-list">
                        <div className="min-w-0">
                          <div className="truncate font-medium">{item.title}</div>
                          {item.description && <div className="truncate text-caption text-[var(--eh-text-faint)]">{item.description}</div>}
                        </div>
                        <span className="text-caption text-[var(--eh-text-faint)]">{item.kind}</span>
                      </div>
                    ))}
                  </div>
                </>
              )}

              {dependencies.length > 0 && !hasImpact && (
                <>
                  <Label note={`${dependencies.length} recorded`}>Dependencies</Label>
                  <div className="divide-y divide-[var(--eh-border-subtle)] border-t border-[var(--eh-border-subtle)]">
                    {dependencies.map((dep, idx) => (
                      <div
                        key={`${dep.subjectKind}-${dep.subjectId}-${dep.capability}-${idx}`}
                        className="flex items-center justify-between py-2.5 text-caption"
                      >
                        <span>
                          <b className="font-medium text-[var(--eh-text)]">{dep.subjectKind}</b> {dep.subjectId} · {dep.capability}
                        </span>
                        <span className="text-[var(--eh-text-faint)]">{dep.origin}</span>
                      </div>
                    ))}
                  </div>
                </>
              )}

              <Label note={`${activity.length} ${activity.length === 1 ? "event" : "events"}`}>Recent activity</Label>
              <div data-testid="connection-detail-activity" className="border-t border-[var(--eh-border-subtle)]">
                {activity.length === 0 ? (
                  <p className="py-3 text-caption text-[var(--eh-text-faint)]">No gate decisions recorded for this connection yet.</p>
                ) : (
                  <div className="divide-y divide-[var(--eh-border-subtle)]">
                    {activity.map((row) => (
                      <div
                        key={row.id}
                        data-testid={`ledger-row-${row.id}`}
                        className="flex items-start justify-between gap-3 py-3 text-caption"
                      >
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="font-mono text-[var(--eh-text)]">{row.tool}</span>
                            <Badge
                              tone={
                                row.decision === "deny" || row.decision === "denied" || row.decision === "blocked" ? "danger" : "neutral"
                              }
                            >
                              {formatDecisionLabel(row.decision)}
                            </Badge>
                            {row.inboundClient && (
                              <Badge tone="neutral" data-testid={`ledger-inbound-${row.id}`}>
                                via {row.inboundClient}
                              </Badge>
                            )}
                            {row.standingOk && <Badge tone="neutral">Standing OK</Badge>}
                          </div>
                          <div className="mt-0.5 text-[var(--eh-text-faint)]">
                            {row.group} · {row.space} · {row.agent}
                            {row.task ? ` · ${row.task}` : ""}
                          </div>
                        </div>
                        <span className="shrink-0 tabular-nums text-[var(--eh-text-faint)]">{formatWhen(row.at)}</span>
                      </div>
                    ))}
                  </div>
                )}
                {activityHasMore && (
                  <div className="pt-2 pb-4">
                    <Button
                      variant="secondary"
                      size="sm"
                      loading={loadingOlder}
                      onClick={() => {
                        loadOlderActivity().catch(() => undefined);
                      }}
                    >
                      Load older
                    </Button>
                  </div>
                )}
              </div>
            </>
          )}

          {previewAccount && (
            <>
              <Label note="Ask me sends it to Needs you first">What your assistant may do</Label>
              {previewAccount.rules.map((rule, i) => (
                <PermissionRow
                  key={rule.id}
                  testId={`permission-group-${rule.id}`}
                  first={i === 0}
                  title={rule.title}
                  detail={rule.detail}
                  fixedCore={rule.fixedCore}
                  value={toToolPerm(rule.policy)}
                  onChange={(policy) => onPreviewUpdate?.({ rule: { id: rule.id, policy } })}
                />
              ))}

              <Label note="This week">Recently used for</Label>
              <div data-testid="connection-detail-activity" className="border-t border-[var(--eh-border-subtle)]">
                {previewAccount.recentActivity.length === 0 ? (
                  <p className="py-3 text-caption text-[var(--eh-text-faint)]">No recent activity for this account yet.</p>
                ) : (
                  <div className="divide-y divide-[var(--eh-border-subtle)]">
                    {previewAccount.recentActivity.map((item) => (
                      <div key={item.id} className="flex items-start justify-between gap-3 py-3.5">
                        <div className="min-w-0 flex-1">
                          <div className="text-body-lg text-[var(--eh-text)]">{item.title}</div>
                          <div className="text-caption text-[var(--eh-text-faint)]">{item.detail}</div>
                        </div>
                        <span className="shrink-0 text-caption text-[var(--eh-text-faint)]">{item.when}</span>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </>
          )}

          {morePreview && (
            <>
              {broken && (
                <>
                  <Label note={`${morePreview.waiting.length} tasks`}>Waiting on this</Label>
                  {morePreview.waiting.map((w) => (
                    <div key={w.title} className="flex items-center gap-3 border-t border-[var(--eh-border-subtle)] py-3.5">
                      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span className="text-body-lg">{w.title}</span>
                        <span className="text-caption text-[var(--eh-text-faint)]">{w.detail}</span>
                      </span>
                      <span className="text-caption text-[var(--eh-text-faint)]">{w.trail}</span>
                    </div>
                  ))}
                </>
              )}
              <Label note="Ask me sends it to Needs you first">What your assistant may do</Label>
              {morePreview.abilities.map((a, i) => (
                <PermissionRow
                  key={a.title}
                  first={i === 0}
                  title={a.title}
                  value={previewPerms[a.title] ?? a.permission}
                  onChange={(v) => setPreviewPerms((p) => ({ ...p, [a.title]: v }))}
                />
              ))}
            </>
          )}
        </div>
        <aside className="w-[380px] shrink-0 border-l border-[var(--eh-border-subtle)] p-6">
          <p className="mb-2.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Status</p>
          {sidebarRows.map(([k, v]) => (
            <div key={k} className="flex justify-between gap-4 border-b border-[var(--eh-border-subtle)] py-[9px] text-list">
              <span className="text-[var(--eh-text-faint)]">{k}</span>
              <span className="text-right">{v}</span>
            </div>
          ))}
          {usedByChips.length > 0 && (
            <>
              <p className="mt-[26px] mb-2.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Used by</p>
              <div className="flex flex-wrap gap-1.5">
                {usedByChips.map((chip) => (
                  <span
                    key={chip}
                    className="inline-flex h-[26px] items-center rounded-full bg-[var(--eh-surface-raised)] px-2.5 text-caption text-[var(--eh-text-muted)]"
                  >
                    {chip}
                  </span>
                ))}
              </div>
            </>
          )}
          <p className="mt-[26px] mb-2.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Your data</p>
          <p className="text-caption leading-[1.6] text-[var(--eh-text-muted)]">
            {isMail
              ? "Email is read on your server and never stored anywhere else. The sign-in token is kept encrypted on this computer."
              : "Data is read on your server and never stored anywhere else. Sign-in credentials stay encrypted on this computer."}
          </p>
        </aside>
      </div>
    </div>
  );
}
