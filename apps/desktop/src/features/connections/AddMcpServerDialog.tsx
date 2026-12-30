import { useCallback, useEffect, useMemo, useState } from "react";
import type { ConnectionFlow, ConnectionView, GroupPolicy, McpProbe, SpaceView } from "@/api/types.ts";
import { Button, Checkbox, Dialog, Icon, Input, cn, useToast } from "@/design-system/index.ts";
import { WarmButton, WarmDot, WarmSelect } from "@/design-system/warm/Warm.tsx";
import { findMcpCatalogEntry } from "@/features/settings/pluginsCatalog.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { PERMISSIONS, PermissionRow, permissionLabel } from "./PermissionRow.tsx";
import { knownServer, type ToolPermission } from "./serverStubs.ts";
import { SpaceChips } from "@/features/spaces/SpaceChips.tsx";

type SignIn = "oauth" | "key" | "none";
const FLOW_POLL_MS = 1_500;

/** What an address names: a remote server by URL, or a command run on this computer. */
export function readServerAddress(
  raw: string,
): { transport: "http" | "stdio"; key: string; command: string; args: string; url: string } | null {
  const text = raw.trim();
  if (!text) return null;
  if (/^https?:\/\//i.test(text)) {
    let host = "";
    try {
      host = new URL(text).hostname;
    } catch {
      return null;
    }
    const parts = host.split(".").filter((p) => !["mcp", "api", "www"].includes(p));
    const key = (parts.length > 1 ? parts[parts.length - 2] : parts[0]) ?? "server";
    return { transport: "http", key, command: "", args: "", url: text };
  }
  const [command = "", ...rest] = text.split(/\s+/);
  const pkg = rest.find((a) => !a.startsWith("-")) ?? command;
  const key =
    pkg
      .replace(/^@[^/]+\//, "")
      .replace(/^(mcp-|server-)+/, "")
      .replace(/(-mcp|-server)+$/, "") || "server";
  return { transport: "stdio", key, command, args: rest.join(" "), url: "" };
}

/** "search_issues, get_issue + 6 more": the first few tool names of a group. */
function toolList(names: readonly string[], first: number): string {
  return names.length > first ? `${names.slice(0, first).join(", ")} + ${names.length - first} more` : names.join(", ");
}

/** A one-colour brand mark inked in the text colour, for the address field. */
function LogoMark({ logo }: { logo?: string }) {
  if (!logo) return null;
  return (
    <span
      aria-hidden="true"
      className="h-4 w-4 shrink-0 bg-[var(--eh-text)]"
      style={{ mask: `url("${logo}") center / contain no-repeat` }}
    />
  );
}

function groupLabel(id: string): string {
  switch (id) {
    case "read":
      return "Read & search";
    case "change":
      return "Create & update";
    case "delete":
      return "Delete & remove";
    default:
      return id;
  }
}

export interface AddMcpServerDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  spaces?: readonly SpaceView[];
  defaultSpaceId?: number;
  onAdded?: (connection?: ConnectionView) => void;
  /** `drawer` draws it as the Apps page's right-hand panel (W7.1) instead of a centred dialog; same flow and test ids. */
  variant?: "dialog" | "drawer";
}

/**
 * Add an outbound MCP server.
 * On a live server, probes via `POST /api/connections/mcp/probe` and adds via `POST /api/connections/mcp`
 * (vault-sealing any API key and running real OAuth flows on `202`). Preview mode uses sample stubs.
 */
export function AddMcpServerDialog({
  open,
  onOpenChange,
  spaces = [],
  defaultSpaceId,
  onAdded,
  variant = "dialog",
}: AddMcpServerDialogProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const isLive = Boolean(!isPreview && client);
  const { pushToast } = useToast();

  const [address, setAddress] = useState("");
  const [signIn, setSignIn] = useState<SignIn>("key");
  const [apiKey, setApiKey] = useState("");
  const [selectedSpaces, setSelectedSpaces] = useState<number[]>([defaultSpaceId ?? 1]);
  const [confirmInstall, setConfirmInstall] = useState(false);
  const [busy, setBusy] = useState(false);
  const [probing, setProbing] = useState(false);
  const [probe, setProbe] = useState<McpProbe | null>(null);
  const [probeError, setProbeError] = useState<string | null>(null);
  const [pendingFlow, setPendingFlow] = useState<ConnectionFlow | null>(null);
  const [flowPollTick, setFlowPollTick] = useState(0);
  const [perms, setPerms] = useState<Record<string, ToolPermission>>({});

  useEffect(() => {
    if (!open) return;
    setAddress("");
    setSignIn("key");
    setApiKey("");
    setSelectedSpaces([defaultSpaceId ?? 1]);
    setConfirmInstall(false);
    setBusy(false);
    setProbing(false);
    setProbe(null);
    setProbeError(null);
    setPendingFlow(null);
    setFlowPollTick(0);
    setPerms({});
  }, [defaultSpaceId, open]);

  const server = useMemo(() => readServerAddress(address), [address]);
  const known = !isLive && server?.transport === "http" ? knownServer(server.key) : null;

  // Preview mode: recognised host defaults to OAuth.
  useEffect(() => {
    if (isLive) return;
    setSignIn(known?.oauth ? "oauth" : "key");
  }, [isLive, known]);

  const applyPolicies = useCallback(
    async (connectionId: string) => {
      if (!client || !probe) return;
      const groups: Record<string, GroupPolicy> = {};
      for (const g of probe.groups) {
        const picked = perms[g.id];
        if (picked && picked !== g.defaultPolicy) groups[g.id] = picked;
      }
      if (Object.keys(groups).length > 0) {
        await client.patchConnection(connectionId, { groups }).catch(() => undefined);
      }
    },
    [client, perms, probe],
  );

  // Live mode: poll active OAuth flow when `POST /api/connections/mcp` returned 202.
  useEffect(() => {
    if (!isLive || !client || !pendingFlow) return undefined;
    let active = true;
    const timer = window.setTimeout(() => {
      client
        .getConnectionFlow(pendingFlow.flowId)
        .then(async (next) => {
          if (!active) return;
          setPendingFlow(next);
          if (next.state === "completed") {
            await applyPolicies(next.connectionId);
            if (!active) return;
            pushToast({ title: "MCP server connected", tone: "success" });
            onAdded?.();
            onOpenChange(false);
          } else if (next.state === "failed" || next.state === "expired") {
            setProbeError(next.error || "Sign-in did not complete.");
            setPendingFlow(null);
          } else {
            setFlowPollTick((t) => t + 1);
          }
        })
        .catch(() => {
          if (active) setFlowPollTick((t) => t + 1);
        });
    }, FLOW_POLL_MS);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [applyPolicies, client, flowPollTick, isLive, onAdded, onOpenChange, pendingFlow, pushToast]);

  const inspectServer = async (target: NonNullable<typeof server>) => {
    if (!client) return;
    setProbing(true);
    setProbeError(null);
    setProbe(null);
    try {
      const req =
        target.transport === "http"
          ? { url: target.url }
          : { command: target.command, args: target.args ? target.args.split(/\s+/).filter(Boolean) : [] };
      const result = await client.probeMcpServer(req);
      setProbe(result);
      setSignIn(result.auth === "oauth" ? "oauth" : result.auth === "api_key" ? "key" : "none");
      const defaults: Record<string, ToolPermission> = {};
      for (const g of result.groups) {
        defaults[g.id] = g.defaultPolicy === "allow" ? "allow" : g.defaultPolicy === "never" ? "never" : "ask";
      }
      setPerms(defaults);
    } catch (err) {
      setProbeError(err instanceof Error ? err.message : "Could not inspect this MCP server.");
    } finally {
      setProbing(false);
    }
  };

  const previewGroups = isPreview ? (known?.tools ?? []) : [];
  const previewToolCount = previewGroups.reduce((n, g) => n + g.tools.length, 0);
  const liveGroups = isLive ? (probe?.groups ?? []) : [];
  const keyName = server ? `${server.key.toUpperCase().replace(/[^A-Z0-9]+/g, "_")}_API_KEY` : "";

  const toggleSpace = (spaceId: number) => {
    setSelectedSpaces((prev) => {
      if (prev.includes(spaceId)) return prev.length > 1 ? prev.filter((id) => id !== spaceId) : prev;
      return [...prev, spaceId];
    });
  };

  const add = async () => {
    if (!server) return;
    if (isLive && client) {
      setBusy(true);
      setProbeError(null);
      try {
        const result = await client.addMcpConnection({
          ...(server.transport === "http"
            ? { url: server.url }
            : { command: server.command, args: server.args ? server.args.split(/\s+/).filter(Boolean) : [] }),
          label: probe?.serverInfo?.title ?? probe?.serverInfo?.name ?? server.key,
          ...(selectedSpaces.length > 0 ? { spaces: selectedSpaces } : {}),
          ...(signIn === "key" && apiKey.trim() ? { apiKey: apiKey.trim() } : {}),
          ...(server.transport === "stdio" || probe?.install ? { confirmInstall } : {}),
        });
        if (result.kind === "ready") {
          await applyPolicies(result.connection.id);
          pushToast({ title: `${result.connection.label} connected`, tone: "success" });
          onAdded?.(result.connection);
          onOpenChange(false);
        } else {
          setPendingFlow(result.flow);
          getDesktopBridge()
            .shell.openExternal(result.flow.authorizeUrl)
            .catch(() => undefined);
        }
      } catch (err) {
        const msg = err instanceof Error ? err.message : "Could not add MCP server.";
        setProbeError(msg);
        pushToast({ title: "Couldn't add MCP server", description: msg, tone: "danger" });
      } finally {
        setBusy(false);
      }
      return;
    }

    const entry = findMcpCatalogEntry("custom-mcp");
    if (!entry) return;
    setBusy(true);
    try {
      const prompt = entry.buildSetupPrompt({
        serverKey: server.key,
        transport: server.transport,
        command: server.command,
        args: server.args,
        url: server.url,
        ...(signIn === "key" ? { envVarName: keyName } : {}),
      });
      const notes = [
        signIn === "oauth" ? `Sign in with OAuth on ${known?.name ?? "the app's site"}; no API key.` : "",
        ...previewGroups.map((g) => `${g.title} (${g.tools.join(", ")}): ${permissionLabel(perms[g.title] ?? g.permission)}.`),
      ].filter(Boolean);
      await store.getState().sendPrompt(1, notes.length ? `${prompt}\n\nWhat each tool may do:\n${notes.join("\n")}` : prompt);
      pushToast({ title: "Your assistant is adding it", description: "Follow along in Main chat.", tone: "success" });
      onOpenChange(false);
    } catch (err) {
      pushToast({ title: "Couldn't start adding it", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setBusy(false);
    }
  };

  const needsInstallConfirm = Boolean(isLive && (server?.transport === "stdio" || probe?.install));
  const submitDisabled =
    !server || busy || Boolean(pendingFlow) || (isLive && signIn === "key" && !apiKey.trim()) || (needsInstallConfirm && !confirmInstall);

  const drawer = variant === "drawer";
  const close = () => onOpenChange(false);
  const toolsTotal = liveGroups.length > 0 ? (probe?.tools.length ?? 0) : previewToolCount;
  const foundName =
    probe?.serverInfo?.title ??
    probe?.serverInfo?.name ??
    (known ? `Found ${known.name}` : server?.transport === "http" ? "Remote server" : "Runs on this computer");
  const onlySpace = selectedSpaces.length === 1 ? spaces.find((sp) => sp.id === selectedSpaces[0])?.name : undefined;
  const note = pendingFlow
    ? "Waiting for browser sign-in…"
    : previewGroups.length || liveGroups.length
      ? drawer
        ? `Anything that changes data starts on Ask me.${onlySpace ? ` Runs only in ${onlySpace}.` : ""}`
        : "Anything that changes data starts on Ask me"
      : isLive
        ? "Keys are sealed in the server vault"
        : "Your assistant sets it up in Main chat";
  const submitLabel = signIn === "oauth" ? "Sign in and add" : "Add server";
  const submit = () => {
    add().catch(() => undefined);
  };

  const authOptions = isLive
    ? ([
        ...(probe?.auth === "oauth" || !probe ? [["oauth", "OAuth"] as const] : []),
        ["key", "API key"] as const,
        ["none", drawer ? "None" : "No sign-in"] as const,
      ] as const)
    : ([
        ...(known?.oauth ? [["oauth", drawer ? `${known.name} sign-in` : `Sign in on ${known.name}`] as const] : []),
        ["key", "API key"] as const,
        ["none", drawer ? "None" : "No sign-in"] as const,
      ] as const);

  const lbl = drawer ? "wk-lbl" : "mt-5 mb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase";

  const toolRows: { key: string; title: string; detail?: string; value: ToolPermission; set: (v: ToolPermission) => void }[] =
    liveGroups.length > 0
      ? liveGroups.map((g) => {
          const toolNames = (probe?.tools ?? []).filter((t) => t.group === g.id).map((t) => t.name);
          const detail = toolList(toolNames, drawer ? 2 : 3);
          const fallback: ToolPermission = g.defaultPolicy === "allow" ? "allow" : g.defaultPolicy === "never" ? "never" : "ask";
          return {
            key: g.id,
            title: `${groupLabel(g.id)} (${g.tools})`,
            ...(detail ? { detail } : {}),
            value: perms[g.id] ?? fallback,
            set: (v: ToolPermission) => setPerms((p) => ({ ...p, [g.id]: v })),
          };
        })
      : previewGroups.map((g) => ({
          key: g.title,
          title: g.title,
          detail: toolList(g.tools, drawer ? 2 : 3),
          value: perms[g.title] ?? g.permission,
          set: (v: ToolPermission) => setPerms((p) => ({ ...p, [g.title]: v })),
        }));

  const body = (
    <>
      <p className={drawer ? "wk-lbl" : "mb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase"}>
        Server address
      </p>
      <div className="flex items-center gap-2">
        <label
          className={
            drawer
              ? "a7-addr flex-1"
              : "flex h-10 flex-1 items-center gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-3 focus-within:border-[var(--eh-border-heavy)]"
          }
        >
          {known && drawer && <LogoMark logo={known.mark.logo} />}
          {known && !drawer && (
            <span className="grid h-6 w-6 shrink-0 place-items-center rounded-md bg-[var(--eh-surface-raised)]">
              <span
                className="h-3.5 w-3.5 bg-[var(--eh-text)]"
                style={{
                  mask: `url("${known.mark.logo}") center / contain no-repeat`,
                }}
              />
            </span>
          )}
          <input
            data-testid="add-mcp-address"
            aria-label="Server address"
            value={address}
            onChange={(e) => {
              setAddress(e.target.value);
              if (isLive) {
                setProbe(null);
                setProbeError(null);
                setConfirmInstall(false);
              }
            }}
            placeholder="https://mcp.example.com/mcp"
            spellCheck={false}
            className={
              drawer
                ? undefined
                : "min-w-0 flex-1 bg-transparent text-list text-[var(--eh-text)] outline-none placeholder:text-[var(--eh-text-faint)]"
            }
          />
          {server &&
            (drawer ? (
              <Icon name="check" aria-hidden="true" className="h-4 w-4 shrink-0 text-[var(--eh-success)]" />
            ) : (
              <span className="flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
                <span className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />
                {foundName}
              </span>
            ))}
        </label>
        {isLive &&
          (drawer ? (
            <WarmButton
              size="sm"
              data-testid="add-mcp-probe"
              disabled={!server || probing}
              onClick={() => {
                if (server) inspectServer(server).catch(() => undefined);
              }}
            >
              {probing ? "Inspecting…" : "Inspect"}
            </WarmButton>
          ) : (
            <Button
              variant="secondary"
              size="lg"
              data-testid="add-mcp-probe"
              disabled={!server || probing}
              loading={probing}
              onClick={() => {
                if (server) inspectServer(server).catch(() => undefined);
              }}
            >
              Inspect
            </Button>
          ))}
      </div>
      {drawer && server && (
        <p className="a7-found">
          <WarmDot tone="ok" />
          <span>{foundName}</span>
          {toolsTotal > 0 && <span>· {toolsTotal} tools</span>}
        </p>
      )}

      {probeError && (
        <p role="status" data-testid="add-mcp-error" className="mt-2.5 text-caption text-[var(--eh-danger-text)]">
          {probeError}
        </p>
      )}

      {pendingFlow && (
        <div
          data-testid="add-mcp-oauth-waiting"
          className="mt-4 flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3.5 py-3 text-list"
        >
          <span>Finish signing in at the provider window. This closes by itself once connected.</span>
          <Button
            variant="secondary"
            size="sm"
            onClick={() => {
              getDesktopBridge()
                .shell.openExternal(pendingFlow.authorizeUrl)
                .catch(() => undefined);
            }}
          >
            Open sign-in page again
          </Button>
        </div>
      )}

      <p className={lbl}>Sign in with</p>
      <div
        role="radiogroup"
        aria-label="Sign in with"
        className={drawer ? "a7-signin" : "flex gap-1 rounded-[var(--eh-radius-md)] bg-[var(--eh-surface-raised)] p-[3px]"}
      >
        {authOptions.map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="radio"
            aria-checked={signIn === id}
            data-testid={`add-mcp-signin-${id}`}
            onClick={() => setSignIn(id)}
            className={
              drawer
                ? undefined
                : cn(
                    "h-8 flex-1 rounded-[var(--eh-radius-sm)] text-list transition-colors",
                    signIn === id
                      ? "bg-[var(--eh-bg)] font-semibold text-[var(--eh-text)]"
                      : "text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
                  )
            }
          >
            {label}
          </button>
        ))}
      </div>

      {isLive && signIn === "key" ? (
        drawer ? (
          <label className="wk-inp mt-3">
            <input
              type="password"
              aria-label="API key"
              data-testid="add-mcp-api-key"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder="API key, sealed in the vault"
            />
          </label>
        ) : (
          <div className="mt-3">
            <Input
              label="API key"
              type="password"
              data-testid="add-mcp-api-key"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder="Sealed in the vault — never stored in chat"
            />
          </div>
        )
      ) : drawer && signIn === "oauth" ? null : (
        <p className="mt-2.5 text-caption text-[var(--eh-text-muted)]">
          {signIn === "oauth" ? (
            <>You&apos;ll sign in on {known?.name ?? "the server"}&apos;s own page. OpenSecond never sees your password.</>
          ) : signIn === "key" ? (
            <>
              You&apos;ll paste the key on a private one-time page, never in chat
              {keyName && (
                <>
                  {" "}
                  (saved as <b className="font-semibold text-[var(--eh-text)]">{keyName}</b>)
                </>
              )}
              .
            </>
          ) : (
            <>
              Running a server on this computer instead? Use a command like{" "}
              <b className="font-semibold text-[var(--eh-text)]">npx @acme/mcp</b>
            </>
          )}
        </p>
      )}

      {isLive && <SpaceChips className="mt-4" label="Spaces" spaces={spaces} selected={selectedSpaces} onToggle={toggleSpace} />}

      {needsInstallConfirm && (
        <div
          data-testid="add-mcp-confirm-install"
          className="mt-4 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-3"
        >
          <Checkbox
            checked={confirmInstall}
            onCheckedChange={setConfirmInstall}
            label="Allow running this local command"
            description="Local stdio servers execute on your machine. Confirm only commands you trust."
          />
        </div>
      )}

      {server && (
        <>
          <p className={lbl}>
            {liveGroups.length > 0
              ? `${probe?.tools.length ?? 0} tools found · ${drawer ? "what each group may do" : "choose what each group may do"}`
              : previewGroups.length > 0
                ? `${previewToolCount} tools found · ${drawer ? "what each may do" : "choose what each may do"}`
                : "Tools"}
          </p>
          {toolRows.length > 0 ? (
            drawer ? (
              <div data-testid="add-mcp-tools">
                {toolRows.map((r) => (
                  <div key={r.key} className="a7-tool">
                    <div>
                      <b>{r.title}</b>
                      {r.detail && <p>{r.detail}</p>}
                    </div>
                    <WarmSelect label={`What “${r.title}” may do`} value={r.value} options={PERMISSIONS} onChange={r.set} />
                  </div>
                ))}
              </div>
            ) : (
              <div data-testid="add-mcp-tools" className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3.5">
                {toolRows.map((r, i) => (
                  <PermissionRow
                    key={r.key}
                    first={i === 0}
                    title={r.title}
                    {...(r.detail ? { detail: r.detail } : {})}
                    value={r.value}
                    onChange={r.set}
                  />
                ))}
              </div>
            )
          ) : (
            <p className="text-caption text-[var(--eh-text-muted)]">
              {isLive
                ? "Click Inspect to discover this server's tools and sign-in mode before adding."
                : "You choose what each tool may do once your server can list them."}
            </p>
          )}
        </>
      )}
    </>
  );

  if (drawer) {
    if (!open) return null;
    return (
      <aside
        role="dialog"
        aria-labelledby="add-mcp-title"
        data-testid="add-mcp-dialog"
        className="a7-drawer"
        onKeyDown={(e) => {
          if (e.key === "Escape") close();
        }}
      >
        <div className="mb-1 flex items-start gap-3">
          <div className="min-w-0 flex-1">
            <h2 id="add-mcp-title" className="text-page-title font-semibold text-[var(--eh-text)]">
              Add an MCP server
            </h2>
            <p className="mt-0.5 text-list text-[var(--eh-text-muted)]">For any app or tool that isn&apos;t in the list yet</p>
          </div>
          <button type="button" className="a7-x" aria-label="Close" onClick={close}>
            <Icon name="x" aria-hidden="true" className="h-4 w-4" />
          </button>
        </div>
        {body}
        <div className="a7-foot">
          <p>{note}</p>
          <div className="flex justify-end gap-2">
            <WarmButton tone="quiet" onClick={close}>
              Cancel
            </WarmButton>
            <WarmButton tone="sun" data-testid="add-mcp-submit" disabled={submitDisabled} onClick={submit}>
              {busy ? "Adding…" : submitLabel}
            </WarmButton>
          </div>
        </div>
      </aside>
    );
  }

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      className="max-w-[620px]"
      title="Add an MCP server"
      description="For any app or tool that is not in the directory yet"
      data-testid="add-mcp-dialog"
      footer={
        <div className="flex w-full items-center gap-3">
          <span className="flex-1 text-caption text-[var(--eh-text-faint)]">{note}</span>
          <Button variant="ghost" size="lg" onClick={close}>
            Cancel
          </Button>
          <Button variant="primary" size="lg" data-testid="add-mcp-submit" loading={busy} disabled={submitDisabled} onClick={submit}>
            {submitLabel}
          </Button>
        </div>
      }
    >
      {body}
    </Dialog>
  );
}
