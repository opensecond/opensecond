import { useState, type ReactNode } from "react";
import { Button, Icon, LogoTile, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { CATEGORIES, type DirectoryEntry } from "./directory.ts";
import { PermissionRow } from "./PermissionRow.tsx";
import { attentionDetails, type ToolPermission } from "./serverStubs.ts";

function Label({ children, note }: { children: ReactNode; note?: string }) {
  return (
    <div className="mt-7 mb-1 flex items-baseline justify-between text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
      <span>{children}</span>
      {note && <span className="text-caption font-normal tracking-normal normal-case">{note}</span>}
    </div>
  );
}

/**
 * D2 · One connection that needs you (sign-in expired). What waits on it, what the assistant may do there and its
 * health history need the server (`attentionDetails`), so they show in preview only.
 */
/**
 * One connection's page. A connection that needs you leads with the fix (D2); a healthy one shows what the assistant
 * may do there and its status, with its full setup one click away.
 */
export function ConnectionDetail({
  entry,
  onBack,
  onSignIn,
  onSettings,
}: {
  entry: DirectoryEntry;
  onBack: () => void;
  onSignIn: () => void;
  /** Opens this connection's full setup, when it has one. */
  onSettings?: () => void;
}) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const broken = entry.state === "attention";
  const more = attentionDetails(isPreview);
  const [perms, setPerms] = useState<Record<string, ToolPermission>>({});
  const signIn = /auth|sign|token|expired|login/i.test(entry.problem ?? "");
  const category = CATEGORIES.find((c) => c.id === entry.category)?.label;

  const remind = () =>
    store
      .getState()
      .sendPrompt(1, `Remind me tonight at 8 PM to sign in to ${entry.name} again.`)
      .then(() => pushToast({ title: "Your assistant will remind you tonight", tone: "success" }))
      .catch(() => undefined);

  return (
    <div data-testid="connection-detail" className="flex h-full min-h-0 flex-col bg-[var(--eh-bg)] text-[var(--eh-text)]">
      <header className="flex items-center gap-4 border-b border-[var(--eh-border-subtle)] px-8 pt-[22px] pb-5">
        <LogoTile src={entry.mark.logo} mono={entry.mark.mono} size="lg" className="h-[52px] w-[52px]">
          <Icon name={entry.mark.icon ?? "plug"} className="h-[22px] w-[22px]" />
        </LogoTile>
        <div className="min-w-0 flex-1">
          <p className="mb-1.5 text-caption text-[var(--eh-text-faint)]">
            <button type="button" data-testid="connection-detail-back" className="hover:text-[var(--eh-text)]" onClick={onBack}>
              Connections
            </button>
            {category && ` · ${category}`}
          </p>
          <h1 className="flex items-center gap-3 text-screen-title font-semibold tracking-[-0.02em]">
            {entry.name}
            {broken ? (
              <span className="rounded-full bg-[var(--eh-text)] px-2.5 py-0.5 text-caption font-semibold tracking-normal text-[var(--eh-bg)]">
                Needs you
              </span>
            ) : (
              <span className="flex items-center gap-1.5 text-caption font-normal tracking-normal text-[var(--eh-text-muted)]">
                <span
                  className={`h-1.5 w-1.5 rounded-full ${entry.state === "paused" ? "bg-[var(--eh-text-faint)]" : "bg-[var(--eh-success)]"}`}
                />
                {entry.state === "paused" ? "Paused" : entry.readOnly ? "Read only" : "Connected"}
              </span>
            )}
          </h1>
          <p className="mt-1 truncate text-list text-[var(--eh-text-muted)]">{broken ? entry.problem : entry.detail}</p>
        </div>
        {broken ? (
          <Button variant="ghost" size="lg" onClick={onSignIn}>
            Disconnect
          </Button>
        ) : (
          onSettings && (
            <Button variant="secondary" size="lg" data-testid="connection-detail-settings" onClick={onSettings}>
              Settings
            </Button>
          )
        )}
      </header>

      <div className="flex min-h-0 flex-1">
        <div className="min-h-0 max-w-[820px] flex-1 overflow-y-auto px-10 py-6">
          {broken && (
            <div className="rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-[22px]">
              <h2 className="text-lead font-semibold tracking-[-0.01em]">{signIn ? "The sign-in expired" : "It stopped working"}</h2>
              <p className="mt-1.5 text-list leading-[1.6] text-[var(--eh-text-muted)]">
                {signIn
                  ? `${entry.name} asks you to sign in again from time to time. Until you do, your assistant can't use it.`
                  : `Your assistant can't reach ${entry.name} right now. Until it's fixed, anything that needs it waits.`}
              </p>
              <div className="mt-[18px] flex gap-2.5">
                <Button variant="primary" size="lg" data-testid="connection-detail-signin" onClick={onSignIn}>
                  {signIn ? "Sign in again" : "Fix it"}
                </Button>
                <Button
                  variant="secondary"
                  size="lg"
                  onClick={() => {
                    remind().catch(() => undefined);
                  }}
                >
                  Remind me tonight
                </Button>
              </div>
              <p className="mt-3.5 border-t border-[var(--eh-border-subtle)] pt-3.5 text-caption leading-[1.6] text-[var(--eh-text-faint)]">
                Nothing was lost. Your settings stay the same after you sign in.
              </p>
            </div>
          )}

          {more && (
            <>
              {broken && (
                <>
                  <Label note={`${more.waiting.length} tasks`}>Waiting on this</Label>
                  {more.waiting.map((w) => (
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
              <Label>What your assistant may do</Label>
              {more.abilities.map((a, i) => (
                <PermissionRow
                  key={a.title}
                  first={i === 0}
                  title={a.title}
                  value={perms[a.title] ?? a.permission}
                  onChange={(v) => setPerms((p) => ({ ...p, [a.title]: v }))}
                />
              ))}
            </>
          )}
        </div>
        <aside className="w-[380px] shrink-0 border-l border-[var(--eh-border-subtle)] p-6">
          <p className="mb-2.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Status</p>
          {(broken
            ? [["Health", signIn ? "Sign-in expired" : "Not working"] as const, ...(more?.status ?? [])]
            : [["Health", entry.state === "paused" ? "Paused by you" : "Working"] as const]
          ).map(([k, v]) => (
            <div key={k} className="flex justify-between border-b border-[var(--eh-border-subtle)] py-[9px] text-list">
              <span className="text-[var(--eh-text-faint)]">{k}</span>
              <span>{v}</span>
            </div>
          ))}
        </aside>
      </div>
    </div>
  );
}
