import { useCallback, useEffect, useState } from "react";
import type { CatalogEntry, ConnectionView, SpaceView } from "@/api/types.ts";
import { Button, Icon } from "@/design-system/index.ts";
import { ConnectFlowDialog } from "@/features/connections/ConnectFlowDialog.tsx";
import { ConnectionDetail } from "@/features/connections/ConnectionDetail.tsx";
import { GmailGuideButton } from "@/features/connections/GmailSetupGuide.tsx";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const names = new Map([
  ["gmail", "Gmail"],
  ["outlook", "Outlook"],
  ["imap", "IMAP"],
]);

function status(c: ConnectionView) {
  if (c.state === "paused") return "Paused";
  if (c.auth === "expired") return "Sign in again";
  if (c.auth === "needs_setup") return "Setup unfinished";
  if (c.health?.status === "down" || c.state === "needs_you") return "Needs attention";
  if (c.state === "read_only") return "Read only";
  return c.auth === "connected" ? "Connected" : "Check connection";
}

export default function EmailAccountsPane() {
  const client = useWorkspace((s) => s.getClient());
  const space = useWorkspace((s) => s.activeSpaceId);
  const [accounts, setAccounts] = useState<ConnectionView[]>([]);
  const [providers, setProviders] = useState<CatalogEntry[]>([]);
  const [spaces, setSpaces] = useState<SpaceView[]>([]);
  const [selected, select] = useState<string>();
  const [adding, add] = useState<CatalogEntry>();
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const [revision, bump] = useState(0);
  const refresh = useCallback(() => bump((n) => n + 1), []);

  useEffect(() => {
    if (!client) return;
    let current = true;
    setLoading(true);
    void Promise.allSettled([client.listConnections({ kind: "app" }), client.getConnectionsCatalog({}), client.listSpaces()]).then(
      ([list, catalog, access]) => {
        if (!current) return;
        const mail = list.status === "fulfilled" ? list.value.connections.filter((c) => c.kind === "app" && names.has(c.connector)) : [];
        setAccounts(mail.sort((a, b) => Number(b.auth === "connected") - Number(a.auth === "connected")));
        setProviders(catalog.status === "fulfilled" ? catalog.value.entries.filter((e) => e.kind === "app" && names.has(e.id)) : []);
        setSpaces(access.status === "fulfilled" ? access.value.spaces : []);
        setError(
          list.status === "rejected"
            ? "Could not load email accounts."
            : catalog.status === "rejected" || access.status === "rejected"
              ? "Could not load all connection options."
              : "",
        );
        setLoading(false);
      },
    );
    return () => {
      current = false;
    };
  }, [client, revision]);

  if (!client) return <p className="p-6">Connect to your Home to manage email accounts.</p>;
  const detail = accounts.find((c) => c.id === selected);
  const dialog = adding && (
    <ConnectFlowDialog
      entry={null}
      catalogEntry={adding}
      spaces={spaces}
      defaultSpaceId={spaces.find((s) => s.id === space)?.id ?? spaces[0]?.id}
      onConnected={refresh}
      onClose={() => {
        add(undefined);
        refresh();
      }}
    />
  );
  if (detail)
    return (
      <>
        <ConnectionDetail
          backLabel="Email accounts"
          connectionId={detail.id}
          initialConnection={detail}
          spaces={spaces}
          onBack={() => select(undefined)}
          onUpdated={refresh}
          onDeleted={refresh}
          onSignIn={() => add(providers.find((p) => p.id === detail.connector))}
        />
        {dialog}
      </>
    );

  return (
    <div className="wk-spg">
      <div className="flex w-full max-w-[820px] flex-col gap-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 className="text-section-title font-semibold">Email accounts</h2>
          <Button variant="ghost" onClick={refresh} disabled={loading} iconLeft={<Icon name="refresh" />}>
            Refresh
          </Button>
        </div>
        <p className="text-list text-[var(--eh-text-muted)]">
          Manage mailboxes connected directly to OpenSecond. Signing in to an AI provider does not add its email accounts here.
        </p>
        {error && <p role="alert">{error}</p>}
        {accounts.length === 0 && !error && <p role="status">{loading ? "Checking accounts…" : "No email accounts connected yet."}</p>}
        {accounts.length > 0 && (
          <ul className="divide-y divide-[var(--eh-border)] rounded-2xl border border-[var(--eh-border)] bg-[var(--eh-surface-raised)]">
            {accounts.map((c) => (
              <li key={c.id} className="flex flex-wrap items-center gap-4 p-4">
                <div className="min-w-0 flex-1">
                  <div className="break-words text-list font-semibold">{c.account || c.label}</div>
                  <div className="text-caption text-[var(--eh-text-muted)]">
                    {names.get(c.connector)} · {status(c)}
                  </div>
                </div>
                <Button variant="secondary" aria-label={`Manage ${c.account || c.label}`} onClick={() => select(c.id)}>
                  Manage
                </Button>
              </li>
            ))}
          </ul>
        )}
        <h3 className="text-lead font-semibold">Add an email account</h3>
        <div className="flex flex-wrap gap-2">
          {providers.map((p) => (
            <Button
              key={p.id}
              variant="secondary"
              disabled={!spaces.length || !!error}
              iconLeft={<Icon name="plus" />}
              onClick={() => add(p)}
            >
              Add {names.get(p.id)}
            </Button>
          ))}
          {providers.some((p) => p.id === "gmail") && <GmailGuideButton />}
        </div>
        {!loading && !error && (!providers.length || !spaces.length) && <p>No mail setup options are available in this Home.</p>}
        {dialog}
      </div>
    </div>
  );
}
