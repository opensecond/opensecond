import { Suspense, lazy, useCallback, useEffect, useState } from "react";
import { CUSTOM_CLIENT_CALLBACK } from "@/api/connectionCallback.ts";
import { OutlookSetupGuide } from "./OutlookSetupGuide.tsx";
import { GmailSetupGuide } from "./GmailSetupGuide.tsx";
import type { CatalogEntry, ConnectionFlow, ConnectionView, GroupPolicy, ImapTlsMode, SpaceView } from "@/api/types.ts";
import { Button, Checkbox, Dialog, Icon, Input, LogoTile, OsMark, Select, cn, useToast } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { markForConnector } from "./connectorMarks.ts";
import type { DirectoryEntry } from "./directory.ts";
import { PermissionRow, permissionLabel } from "./PermissionRow.tsx";
import { BASIC_OUTLOOK, matchesOutlookAccess, OutlookPermissions } from "./OutlookPermissions.tsx";
import { connectPlan, type ToolPermission } from "./serverStubs.ts";
import { SpaceChips } from "@/features/spaces/SpaceChips.tsx";

const LazyEngineSignInPanel = lazy(() => import("./EngineSignInPanel.tsx").then((m) => ({ default: m.EngineSignInPanel })));

const OAUTH_CONNECTORS = new Set(["gmail", "google-calendar", "google-drive", "outlook", "slack"]);
const ENGINE_IDS = new Set(["codex", "antigravity", "acp", "claude"]);
const FLOW_POLL_MS = 1_500;

const IMAP_PRESETS = [
  { value: "gmail", label: "Gmail (app password)" },
  { value: "icloud", label: "iCloud Mail" },
  { value: "fastmail", label: "Fastmail" },
  { value: "custom", label: "Custom IMAP / SMTP" },
] as const;

const TLS_OPTIONS = [
  { value: "implicit", label: "Implicit TLS (993 / 465)" },
  { value: "start_tls", label: "STARTTLS (143 / 587)" },
] as const;

type Step = "choose" | "sign-in" | "connected" | "handed-off" | "error";

function Steps({ on }: { on: number }) {
  return (
    <div className="mb-6 flex gap-1.5" aria-hidden>
      {[1, 2, 3].map((n) => (
        <i key={n} className={cn("h-[3px] flex-1 rounded-full", n <= on ? "bg-[var(--eh-text)]" : "bg-[var(--eh-border)]")} />
      ))}
    </div>
  );
}

function toPolicy(p: string): ToolPermission {
  if (p === "allow") return "allow";
  if (p === "never") return "never";
  return "ask";
}

function isEngineConnector(id: string): id is "codex" | "antigravity" | "claude" {
  return id === "codex" || id === "antigravity" || id === "claude";
}

export interface ConnectFlowDialogProps {
  /** Preview / legacy directory entry. */
  entry: DirectoryEntry | null;
  /** Live catalog entry from `GET /api/connections/catalog`. */
  catalogEntry?: CatalogEntry | null;
  spaces?: readonly SpaceView[];
  defaultSpaceId?: number;
  onConnected?: (connectionId?: string) => void;
  onClose: () => void;
}

/**
 * Connect an app, IMAP mailbox, curated MCP server, or AI account.
 * In live mode, talks directly to `/api/connections/*` and `/api/runners/{machine}/setup-engine`;
 * in preview mode, plays out the 3-step sample flow.
 */
export function ConnectFlowDialog({ entry, catalogEntry, spaces = [], defaultSpaceId, onConnected, onClose }: ConnectFlowDialogProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const isLiveCatalog = Boolean(!isPreview && client && catalogEntry);

  const [step, setStep] = useState<Step>("choose");
  const [perms, setPerms] = useState<Record<string, ToolPermission>>({});
  const [selectedSpaces, setSelectedSpaces] = useState<number[]>(() => [defaultSpaceId ?? 1]);
  const [accountLabel, setAccountLabel] = useState("");
  const [requestSend, setRequestSend] = useState(false);
  const [outlook, setOutlook] = useState(BASIC_OUTLOOK);
  const [requestWrite, setRequestWrite] = useState(false);
  const [apiKey, setApiKey] = useState("");
  const [showCustomOauth, setShowCustomOauth] = useState(false);
  const [showGuide, setShowGuide] = useState(false);
  const [oauthClientId, setOauthClientId] = useState("");
  const [oauthClientSecret, setOauthClientSecret] = useState("");

  // IMAP form fields
  const [imapPreset, setImapPreset] = useState("gmail");
  const [imapUsername, setImapUsername] = useState("");
  const [imapPassword, setImapPassword] = useState("");
  const [imapEnableSmtp, setImapEnableSmtp] = useState(true);
  const [imapHost, setImapHost] = useState("");
  const [imapPort, setImapPort] = useState("993");
  const [imapTls, setImapTls] = useState<ImapTlsMode>("implicit");
  const [smtpHost, setSmtpHost] = useState("");
  const [smtpPort, setSmtpPort] = useState("465");
  const [smtpTls, setSmtpTls] = useState<ImapTlsMode>("implicit");

  const [activeFlow, setActiveFlow] = useState<ConnectionFlow | null>(null);
  const [flowPollTick, setFlowPollTick] = useState(0);
  const [connectedView, setConnectedView] = useState<ConnectionView | null>(null);
  const [flowError, setFlowError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [attempt, setAttempt] = useState(0);

  const targetId = catalogEntry?.id ?? entry?.id ?? "";
  const targetName = catalogEntry?.title ?? entry?.name ?? "";
  const plan = !isLiveCatalog && entry ? connectPlan(entry) : null;
  const markInfo = catalogEntry ? markForConnector(catalogEntry.id, catalogEntry.kind) : (entry?.mark ?? { icon: "plug" as const });

  useEffect(() => {
    setStep("choose");
    setPerms({});
    setSelectedSpaces([defaultSpaceId ?? 1]);
    setAccountLabel("");
    setRequestSend(false);
    setOutlook(BASIC_OUTLOOK);
    setRequestWrite(false);
    setApiKey("");
    setShowCustomOauth(false);
    setShowGuide(false);
    setOauthClientId("");
    setOauthClientSecret("");
    setImapPreset("gmail");
    setImapUsername("");
    setImapPassword("");
    setImapEnableSmtp(true);
    setImapHost("");
    setImapPort("993");
    setImapTls("implicit");
    setSmtpHost("");
    setSmtpPort("465");
    setSmtpTls("implicit");
    setActiveFlow(null);
    setFlowPollTick(0);
    setConnectedView(null);
    setFlowError(null);
    setBusy(false);
  }, [targetId, defaultSpaceId]);

  // Preview mode: sample sign-in finishes on its own.
  useEffect(() => {
    if (isLiveCatalog || step !== "sign-in") return undefined;
    const t = window.setTimeout(() => setStep("connected"), 2500);
    return () => window.clearTimeout(t);
  }, [isLiveCatalog, step, attempt]);

  const applyChosenPolicies = useCallback(
    async (connectionId: string) => {
      if (!client || !catalogEntry) return;
      const changed: Record<string, GroupPolicy> = {};
      for (const g of catalogEntry.actionGroups) {
        const def = toPolicy(g.defaultPolicy);
        const picked = perms[g.id];
        if (picked && picked !== def && !(g.fixedCore && picked === "allow")) {
          changed[g.id] = picked;
        }
      }
      if (Object.keys(changed).length > 0) {
        await client.patchConnection(connectionId, { groups: changed });
      }
    },
    [catalogEntry, client, perms],
  );

  // Live mode: poll active auth broker flow until completed/failed/expired.
  useEffect(() => {
    if (!isLiveCatalog || !client || step !== "sign-in" || !activeFlow) return undefined;
    let active = true;
    const timer = window.setTimeout(() => {
      client
        .getConnectionFlow(activeFlow.flowId)
        .then(async (next) => {
          if (!active) return;
          if (next.state === "completed") {
            try {
              await applyChosenPolicies(next.connectionId);
            } catch {
              if (!active) return;
              setFlowError(
                "Sign-in succeeded, but your assistant rules could not be saved. Check this account in Connections before using it.",
              );
              setStep("error");
              return;
            }
            if (!active) return;
            setStep("connected");
            onConnected?.(next.connectionId);
          } else if (next.state === "failed" || next.state === "expired") {
            setFlowError(next.error || (next.state === "expired" ? "The sign-in flow expired. Try again." : "Sign-in was not completed."));
            setStep("error");
          } else {
            setFlowPollTick((t) => t + 1);
          }
        })
        .catch(() => {
          // Transient poll error; keep polling on next tick.
          if (active) setFlowPollTick((t) => t + 1);
        });
    }, FLOW_POLL_MS);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [activeFlow, applyChosenPolicies, client, flowPollTick, isLiveCatalog, onConnected, step]);

  if (!entry && !catalogEntry) return null;
  if (showGuide && targetId === "outlook") return <OutlookSetupGuide onClose={() => setShowGuide(false)} />;
  if (showGuide && targetId === "gmail") {
    return (
      <GmailSetupGuide
        onClose={() => setShowGuide(false)}
        onEnter={() => {
          setShowGuide(false);
          setStep("choose");
          setShowCustomOauth(true);
        }}
      />
    );
  }

  const choice = (id: string, fallback: ToolPermission): ToolPermission => perms[id] ?? fallback;

  const toggleSpace = (spaceId: number) => {
    setSelectedSpaces((prev) => {
      if (prev.includes(spaceId)) return prev.length > 1 ? prev.filter((id) => id !== spaceId) : prev;
      return [...prev, spaceId];
    });
  };

  const openExternal = (url: string) => {
    getDesktopBridge()
      .shell.openExternal(url)
      .catch(() => undefined);
  };

  const startLiveFlow = async () => {
    if (!client || !catalogEntry) return;
    setBusy(true);
    setFlowError(null);
    const label = accountLabel.trim() || undefined;
    const spaceList = selectedSpaces.length > 0 ? selectedSpaces : undefined;
    try {
      if (catalogEntry.id === "imap") {
        const res = await client.connectImap({
          preset: imapPreset,
          username: imapUsername.trim(),
          appPassword: imapPassword,
          ...(label ? { label } : {}),
          ...(spaceList ? { spaces: spaceList } : {}),
          enableSmtp: imapEnableSmtp,
          ...(imapPreset === "custom"
            ? {
                imap: { host: imapHost.trim(), port: Number(imapPort) || 993, tls: imapTls },
                ...(imapEnableSmtp && smtpHost.trim()
                  ? { smtp: { host: smtpHost.trim(), port: Number(smtpPort) || 465, tls: smtpTls } }
                  : {}),
              }
            : {}),
        });
        await applyChosenPolicies(res.id);
        setConnectedView(res);
        setStep("connected");
        onConnected?.(res.id);
        return;
      }

      if (catalogEntry.kind === "mcp" && catalogEntry.url) {
        const result = await client.addMcpConnection({
          url: catalogEntry.url,
          name: catalogEntry.id,
          label: label ?? catalogEntry.title,
          ...(spaceList ? { spaces: spaceList } : {}),
          ...(apiKey.trim() ? { apiKey: apiKey.trim() } : {}),
        });
        if (result.kind === "ready") {
          await applyChosenPolicies(result.connection.id);
          setConnectedView(result.connection);
          setStep("connected");
          onConnected?.(result.connection.id);
        } else {
          setActiveFlow(result.flow);
          setStep("sign-in");
          openExternal(result.flow.authorizeUrl);
        }
        return;
      }

      if (OAUTH_CONNECTORS.has(catalogEntry.id)) {
        const customClient =
          showCustomOauth && oauthClientId.trim().length > 0
            ? {
                clientId: oauthClientId.trim(),
                ...(oauthClientSecret.trim() ? { clientSecret: oauthClientSecret.trim() } : {}),
              }
            : undefined;
        const flow = await client.startOAuthConnection({
          connector: catalogEntry.id,
          ...(label ? { label } : {}),
          ...(spaceList ? { spaces: spaceList } : {}),
          ...(catalogEntry.id === "gmail" ? { send: requestSend } : {}),
          ...(catalogEntry.id === "outlook" ? outlook : {}),
          ...(catalogEntry.id === "google-drive" ? { write: requestWrite } : {}),
          ...(customClient ? { client: customClient } : {}),
        });
        if (catalogEntry.id === "outlook" && !matchesOutlookAccess(flow.authorizeUrl, outlook)) {
          throw new Error("The Microsoft sign-in request did not match your choices. Update your Home and try again.");
        }
        setActiveFlow(flow);
        setStep("sign-in");
        openExternal(flow.authorizeUrl);
        return;
      }

      throw new Error(`Open ${catalogEntry.title} from Settings to finish setup.`);
    } catch (err) {
      const msg = err instanceof Error ? err.message : "Could not start connecting.";
      setFlowError(msg);
      pushToast({ title: `Couldn't connect ${targetName}`, description: msg, tone: "danger" });
    } finally {
      setBusy(false);
    }
  };

  const handOff = async () => {
    if (!entry || !plan) return;
    setBusy(true);
    try {
      const rules = plan.abilities.map((a) => `- ${a.title}: ${permissionLabel(choice(a.title, a.permission))}`).join("\n");
      await store
        .getState()
        .sendPrompt(
          1,
          `Connect ${entry.name} for me: find its official MCP server, add it, and sign me in on ${entry.name}'s own page.\nWhat you may do there:\n${rules}`,
        );
      setStep("handed-off");
    } catch (err) {
      pushToast({ title: "Couldn't start connecting it", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setBusy(false);
    }
  };

  const mark = (
    <LogoTile src={markInfo.logo} mono={markInfo.mono} size="row">
      {markInfo.icon ? <Icon name={markInfo.icon} className="h-[18px] w-[18px]" /> : undefined}
    </LogoTile>
  );

  // Live AI engine sign-in (Codex, Antigravity/ACP, Claude)
  if (isLiveCatalog && catalogEntry && ENGINE_IDS.has(catalogEntry.id)) {
    const engine: "codex" | "antigravity" | "claude" =
      catalogEntry.id === "acp" ? "antigravity" : isEngineConnector(catalogEntry.id) ? catalogEntry.id : "claude";
    return (
      <Dialog
        open
        onOpenChange={(o) => !o && onClose()}
        size="lg"
        className="max-w-[560px]"
        title={`Connect ${catalogEntry.title}`}
        description={catalogEntry.description}
        data-testid="connect-flow"
      >
        <Suspense
          fallback={
            <div className="flex items-center gap-2 py-4 text-list text-[var(--eh-text-muted)]">
              <Icon name="loader" className="h-4 w-4 animate-spin" />
              Loading sign-in panel…
            </div>
          }
        >
          <LazyEngineSignInPanel
            engine={engine}
            client={client}
            isPreview={isPreview}
            spaces={spaces}
            initialSpaceIds={selectedSpaces}
            showSpacePicker
            onConnected={() => {
              onConnected?.();
            }}
            onOpenDevices={() => {
              onClose();
              store.getState().navigate({ kind: "settings", pane: "devices" });
            }}
            onFallbackApiKey={() => {
              onClose();
              store.getState().navigate({ kind: "settings", pane: "account" });
            }}
          />
        </Suspense>
      </Dialog>
    );
  }

  const isImap = isLiveCatalog && catalogEntry?.id === "imap";
  const needsApiKey = Boolean(
    isLiveCatalog &&
    catalogEntry?.kind === "mcp" &&
    catalogEntry.authModes.includes("api_key") &&
    !catalogEntry.authModes.includes("oauth"),
  );
  const canSubmitLiveImap =
    !isImap || (imapUsername.trim().length > 0 && imapPassword.length > 0 && (imapPreset !== "custom" || imapHost.trim().length > 0));
  const isOutlook = isLiveCatalog && catalogEntry?.id === "outlook";
  const starterPrompts = isOutlook ? [] : isLiveCatalog ? (catalogEntry?.starterPrompts ?? []) : (plan?.tryAsking ?? []);

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} size="lg" className="max-w-[560px]" data-testid="connect-flow">
      {targetId === "gmail" && ((!showCustomOauth && step === "choose") || step === "error") && (
        <div className="mb-3 flex justify-end">
          <Button variant="secondary" onClick={() => setShowGuide(true)}>
            Gmail setup guide
          </Button>
        </div>
      )}
      {step === "choose" && (
        <div data-testid="connect-step-choose">
          <Steps on={1} />
          <div className="flex items-center gap-3.5">
            {mark}
            <div>
              <h2 className="text-page-title font-semibold tracking-[-0.01em]">Connect {targetName}</h2>
              <p className="mt-0.5 text-caption text-[var(--eh-text-faint)]">Step 1 of 3 · choose what your assistant may do</p>
            </div>
          </div>
          {isOutlook && <OutlookPermissions value={outlook} onChange={setOutlook} />}
          <p className="mt-4 mb-1.5 text-list leading-[1.6] text-[var(--eh-text-muted)]">
            {isOutlook
              ? "Assistant rules apply within the access you approve on Microsoft's sign-in page."
              : "You can change this any time. Anything set to Ask me shows up in Needs you first."}
          </p>

          {isLiveCatalog && catalogEntry ? (
            <>
              {catalogEntry.actionGroups
                .filter((g) => !isOutlook || ((g.id !== "change" || outlook.calendar === "write") && (g.id !== "send" || outlook.send)))
                .map((g, i) => (
                  <PermissionRow
                    key={g.id}
                    testId={`connect-group-${g.id}`}
                    first={i === 0}
                    title={
                      isOutlook && g.id === "read"
                        ? [outlook.readBody ? "Read mail" : "Read mail headers", outlook.calendar === "none" ? "" : " and calendar"].join(
                            "",
                          )
                        : g.label
                    }
                    fixedCore={g.fixedCore}
                    value={choice(g.id, toPolicy(g.defaultPolicy))}
                    onChange={(v) => setPerms((p) => ({ ...p, [g.id]: v }))}
                  />
                ))}

              {isImap && (
                <div
                  data-testid="connect-imap-form"
                  className="mt-4 flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3.5"
                >
                  <div className="flex flex-col gap-1.5">
                    <span className="text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Mail provider</span>
                    <Select options={IMAP_PRESETS} value={imapPreset} onChange={setImapPreset} />
                  </div>
                  <Input
                    label="Email / username"
                    data-testid="imap-username"
                    value={imapUsername}
                    onChange={(e) => setImapUsername(e.target.value)}
                    placeholder="you@example.com"
                  />
                  <Input
                    label="App password"
                    type="password"
                    data-testid="imap-password"
                    value={imapPassword}
                    onChange={(e) => setImapPassword(e.target.value)}
                    placeholder="Sealed in your vault — never echoed"
                  />
                  <Checkbox
                    checked={imapEnableSmtp}
                    onCheckedChange={setImapEnableSmtp}
                    label="Enable SMTP for approved drafts and sends"
                  />
                  {imapPreset === "custom" && (
                    <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                      <Input
                        label="IMAP host"
                        monospace
                        value={imapHost}
                        onChange={(e) => setImapHost(e.target.value)}
                        placeholder="imap.example.com"
                      />
                      <Input label="IMAP port" monospace value={imapPort} onChange={(e) => setImapPort(e.target.value)} placeholder="993" />
                      <div className="sm:col-span-2">
                        <Select options={TLS_OPTIONS} value={imapTls} onChange={(v) => setImapTls(v)} />
                      </div>
                      {imapEnableSmtp && (
                        <>
                          <Input
                            label="SMTP host"
                            monospace
                            value={smtpHost}
                            onChange={(e) => setSmtpHost(e.target.value)}
                            placeholder="smtp.example.com"
                          />
                          <Input
                            label="SMTP port"
                            monospace
                            value={smtpPort}
                            onChange={(e) => setSmtpPort(e.target.value)}
                            placeholder="465"
                          />
                          <div className="sm:col-span-2">
                            <Select options={TLS_OPTIONS} value={smtpTls} onChange={(v) => setSmtpTls(v)} />
                          </div>
                        </>
                      )}
                    </div>
                  )}
                </div>
              )}

              {needsApiKey && (
                <div className="mt-4">
                  <Input
                    label="API key"
                    type="password"
                    value={apiKey}
                    onChange={(e) => setApiKey(e.target.value)}
                    placeholder={`Paste your ${catalogEntry.title} API key`}
                  />
                </div>
              )}

              <div className="mt-4 flex flex-col gap-2.5">
                <Input
                  label="Label (optional)"
                  value={accountLabel}
                  onChange={(e) => setAccountLabel(e.target.value)}
                  placeholder={`e.g. Work ${catalogEntry.title}`}
                />
                <SpaceChips label="Spaces" spaces={spaces} selected={selectedSpaces} onToggle={toggleSpace} />
                {catalogEntry.id === "gmail" && (
                  <Checkbox
                    checked={requestSend}
                    onCheckedChange={setRequestSend}
                    label="Also allow drafting and sending (still asks you first)"
                  />
                )}
                {catalogEntry.id === "google-drive" && (
                  <Checkbox
                    checked={requestWrite}
                    onCheckedChange={setRequestWrite}
                    label="Also request write access (still gated by Ask me / Never)"
                  />
                )}
                {OAUTH_CONNECTORS.has(catalogEntry.id) && (
                  <div className="pt-1">
                    <button
                      type="button"
                      onClick={() => setShowCustomOauth((v) => !v)}
                      className="text-caption text-[var(--eh-text-muted)] underline-offset-2 hover:text-[var(--eh-text)] hover:underline"
                    >
                      {showCustomOauth ? "Hide custom OAuth client" : "Use your own OAuth client"}
                    </button>
                    {showCustomOauth && (
                      <div className="mt-2.5 grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                        {isOutlook || targetId === "gmail" ? (
                          <div
                            data-testid="custom-oauth-help"
                            className="flex flex-wrap items-center gap-3 rounded-xl border border-[var(--eh-border)] p-3 sm:col-span-2"
                          >
                            <p className="min-w-[180px] flex-1 text-caption text-[var(--eh-text-muted)]">
                              {isOutlook
                                ? "Already registered OpenSecond? Use its application ID. For a local desktop client, leave the secret blank."
                                : "Already have a Google web client? Reuse its ID and secret. Otherwise, start with the Gmail API."}
                            </p>
                            <Button variant="secondary" onClick={() => setShowGuide(true)}>
                              {isOutlook ? "Outlook setup guide" : "Gmail setup guide"}
                            </Button>
                          </div>
                        ) : (
                          <p className="text-caption text-[var(--eh-text-muted)] sm:col-span-2">
                            In your provider's settings, register your Home's public URL followed by{" "}
                            <code className="break-all">{CUSTOM_CLIENT_CALLBACK}</code> as the redirect URI. Match the protocol, host and
                            port exactly.
                          </p>
                        )}
                        <Input label="Client ID" monospace value={oauthClientId} onChange={(e) => setOauthClientId(e.target.value)} />
                        <Input
                          label="Client secret (optional)"
                          type="password"
                          value={oauthClientSecret}
                          onChange={(e) => setOauthClientSecret(e.target.value)}
                        />
                      </div>
                    )}
                  </div>
                )}
              </div>
            </>
          ) : (
            plan?.abilities.map((a, i) => (
              <PermissionRow
                key={a.title}
                first={i === 0}
                title={a.title}
                detail={a.detail}
                value={choice(a.title, a.permission)}
                onChange={(v) => setPerms((p) => ({ ...p, [a.title]: v }))}
              />
            ))
          )}

          {flowError && (
            <p role="status" className="mt-3 text-caption text-[var(--eh-danger-text)]">
              {flowError}
            </p>
          )}

          <div className="mt-6 flex items-center gap-2.5">
            <span className="flex-1 text-caption text-[var(--eh-text-faint)]">
              {isImap
                ? "App password is sealed strictly in the vault"
                : isLiveCatalog || isPreview
                  ? `Next: sign in on your ${targetName} page`
                  : "Next: your assistant sets it up in Main chat"}
            </span>
            <Button variant="ghost" size="lg" onClick={onClose}>
              Cancel
            </Button>
            <Button
              variant="primary"
              size="lg"
              data-testid="connect-continue"
              loading={busy}
              disabled={busy || !canSubmitLiveImap || (isOutlook && showCustomOauth && !oauthClientId.trim())}
              onClick={() => {
                if (isLiveCatalog) startLiveFlow().catch(() => undefined);
                else if (isPreview) setStep("sign-in");
                else handOff().catch(() => undefined);
              }}
            >
              {isImap ? "Connect mailbox" : "Continue"}
            </Button>
          </div>
        </div>
      )}

      {step === "sign-in" && (
        <div data-testid="connect-step-sign-in" className="text-center">
          <Steps on={2} />
          <div className="flex items-center justify-center gap-[22px] pt-6 pb-2">
            <span className="grid h-14 w-14 place-items-center rounded-[var(--eh-radius-md)] bg-[var(--eh-surface-raised)]">
              <OsMark size={26} />
            </span>
            <span className="flex gap-1.5" aria-hidden>
              {[0, 1, 2].map((n) => (
                <i
                  key={n}
                  className="h-1.5 w-1.5 animate-pulse rounded-full bg-[var(--eh-text)]"
                  style={{ animationDelay: `${n * 0.2}s` }}
                />
              ))}
            </span>
            <LogoTile src={markInfo.logo} mono={markInfo.mono} size="lg">
              {markInfo.icon ? <Icon name={markInfo.icon} className="h-6 w-6" /> : undefined}
            </LogoTile>
          </div>
          <h2 className="mt-[18px] text-page-title font-semibold tracking-[-0.01em]">Sign in on {targetName}</h2>
          <p className="mx-auto mt-2 max-w-[420px] text-list leading-[1.6] text-[var(--eh-text-muted)]">
            Sign in on the {targetName} page in your browser. Approve only if the permissions match your choices. This window updates on its
            own.
          </p>
          <p className="mx-auto mt-[18px] w-max rounded-full bg-[var(--eh-surface-raised)] px-3.5 py-[7px] text-caption text-[var(--eh-text-muted)]">
            {activeFlow ? `Waiting for ${activeFlow.connectionId}` : `${plan?.signInHost ?? targetName} · waiting for you`}
          </p>
          <div className="mt-6 flex justify-center gap-2.5">
            <Button variant="ghost" size="lg" onClick={() => setStep("choose")}>
              Back
            </Button>
            <Button
              variant="secondary"
              size="lg"
              onClick={() => {
                if (activeFlow?.authorizeUrl) openExternal(activeFlow.authorizeUrl);
                else setAttempt((n) => n + 1);
              }}
            >
              Open the page again
            </Button>
          </div>
        </div>
      )}

      {step === "error" && (
        <div data-testid="connect-step-error">
          <Steps on={2} />
          <h2 className="text-page-title font-semibold tracking-[-0.01em]">Could not finish connecting {targetName}</h2>
          <p className="mt-2 text-list leading-[1.6] text-[var(--eh-danger-text)]">{flowError ?? "The sign-in did not complete."}</p>
          <div className="mt-6 flex justify-end gap-2.5">
            <Button variant="ghost" size="lg" onClick={onClose}>
              Cancel
            </Button>
            <Button variant="primary" size="lg" onClick={() => setStep("choose")}>
              Try again
            </Button>
          </div>
        </div>
      )}

      {step === "connected" && (
        <div data-testid="connect-step-connected">
          <Steps on={3} />
          <span className="grid h-[52px] w-[52px] place-items-center rounded-full bg-[var(--eh-text)] text-[var(--eh-bg)]">
            <Icon name="check" className="h-6 w-6" />
          </span>
          <h2 className="mt-[18px] text-card-title font-semibold tracking-[-0.02em]">{targetName} is connected</h2>
          <p className="mt-2 text-list leading-[1.6] text-[var(--eh-text-muted)]">
            {connectedView?.discovery?.summary ?? plan?.found ?? `Your assistant can now reach ${targetName} using the policies you chose.`}
          </p>
          {starterPrompts.length > 0 && (
            <>
              <p className="mt-[22px] mb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Try asking</p>
              <div className="flex flex-col gap-2">
                {starterPrompts.map((q) => (
                  <span key={q} className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] px-3.5 py-[11px] text-list">
                    “{q}”
                  </span>
                ))}
              </div>
            </>
          )}
          <div className="mt-6 flex justify-end gap-2.5">
            <Button variant="secondary" size="lg" onClick={() => setStep("choose")}>
              See what it can do
            </Button>
            <Button variant="primary" size="lg" onClick={onClose}>
              Done
            </Button>
          </div>
        </div>
      )}

      {step === "handed-off" && (
        <div data-testid="connect-step-handed-off">
          <Steps on={2} />
          <div className="flex items-center gap-3.5">
            {mark}
            <h2 className="text-page-title font-semibold tracking-[-0.01em]">Your assistant is connecting {targetName}</h2>
          </div>
          <p className="mt-3 text-list leading-[1.6] text-[var(--eh-text-muted)]">
            Follow along in Main chat. It asks you to sign in on {targetName}&apos;s own page, and keeps to what you chose here.
          </p>
          <div className="mt-6 flex justify-end">
            <Button variant="primary" size="lg" onClick={onClose}>
              Done
            </Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}
