import { useEffect, useMemo, useState } from "react";
import { Button, Dialog, Select, cn, useToast } from "@/design-system/index.ts";
import { findMcpCatalogEntry } from "@/features/settings/pluginsCatalog.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { knownServer, type ToolPermission } from "./serverStubs.ts";

type SignIn = "oauth" | "key" | "none";

const PERMISSIONS = [
  { value: "allow", label: "Allow" },
  { value: "ask", label: "Ask me" },
  { value: "never", label: "Never" },
] as const;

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

/**
 * A4 · Add an MCP server: an address, how it signs in, what each tool may do, then the assistant sets it up in Main chat
 * (a key goes on a private one-time page, never in chat). Recognising the app and listing its tools are stubs
 * (`serverStubs.ts`); on a real server the tool list waits until the server can list and enforce them.
 */
export function AddMcpServerDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const [address, setAddress] = useState("");
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const [signIn, setSignIn] = useState<SignIn>("key");
  const [busy, setBusy] = useState(false);
  const [perms, setPerms] = useState<Record<string, ToolPermission>>({});

  useEffect(() => {
    if (!open) return;
    setAddress("");
    setSignIn("key");
    setBusy(false);
    setPerms({});
  }, [open]);

  const server = useMemo(() => readServerAddress(address), [address]);
  const known = server?.transport === "http" ? knownServer(server.key) : null;
  // A recognised app signs in on its own site by default; leaving it switches back to an API key.
  useEffect(() => setSignIn(known?.oauth ? "oauth" : "key"), [known]);
  const groups = isPreview ? (known?.tools ?? []) : [];
  const toolCount = groups.reduce((n, g) => n + g.tools.length, 0);
  const keyName = server ? `${server.key.toUpperCase().replace(/[^A-Z0-9]+/g, "_")}_API_KEY` : "";

  const add = async () => {
    const entry = findMcpCatalogEntry("custom-mcp");
    if (!server || !entry) return;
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
        ...groups.map(
          (g) => `${g.title} (${g.tools.join(", ")}): ${PERMISSIONS.find((p) => p.value === (perms[g.title] ?? g.permission))!.label}.`,
        ),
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
          <span className="flex-1 text-caption text-[var(--eh-text-faint)]">
            {groups.length ? "Anything that changes data starts on Ask me" : "Your assistant sets it up in Main chat"}
          </span>
          <Button variant="ghost" size="lg" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button
            variant="primary"
            size="lg"
            data-testid="add-mcp-submit"
            disabled={!server || busy}
            onClick={() => {
              add().catch(() => undefined);
            }}
          >
            {signIn === "oauth" ? "Sign in and add" : "Add server"}
          </Button>
        </div>
      }
    >
      <p className="mb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Server address</p>
      <label className="flex h-10 items-center gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-3 focus-within:border-[var(--eh-border-heavy)]">
        {known && (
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
          value={address}
          onChange={(e) => setAddress(e.target.value)}
          placeholder="https://mcp.example.com/sse"
          spellCheck={false}
          className="min-w-0 flex-1 bg-transparent text-list text-[var(--eh-text)] outline-none placeholder:text-[var(--eh-text-faint)]"
        />
        {server && (
          <span className="flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
            <span className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />
            {known ? `Found ${known.name}` : server.transport === "http" ? "Remote server" : "Runs on this computer"}
          </span>
        )}
      </label>

      <p className="mt-5 mb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Sign in with</p>
      <div
        role="radiogroup"
        aria-label="Sign in with"
        className="flex gap-1 rounded-[var(--eh-radius-md)] bg-[var(--eh-surface-raised)] p-[3px]"
      >
        {(
          [...(known?.oauth ? [["oauth", `Sign in on ${known.name}`] as const] : []), ["key", "API key"], ["none", "No sign-in"]] as const
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="radio"
            aria-checked={signIn === id}
            data-testid={`add-mcp-signin-${id}`}
            onClick={() => setSignIn(id)}
            className={cn(
              "h-8 flex-1 rounded-[var(--eh-radius-sm)] text-list transition-colors",
              signIn === id
                ? "bg-[var(--eh-bg)] font-semibold text-[var(--eh-text)]"
                : "text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
            )}
          >
            {label}
          </button>
        ))}
      </div>
      <p className="mt-2.5 text-caption text-[var(--eh-text-muted)]">
        {signIn === "oauth" ? (
          <>You'll sign in on {known?.name}'s own page. OpenSecond never sees your password.</>
        ) : signIn === "key" ? (
          <>
            You'll paste the key on a private one-time page, never in chat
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

      {server && (
        <>
          <p className="mt-5 mb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
            {groups.length ? `${toolCount} tools found · choose what each may do` : "Tools"}
          </p>
          {groups.length ? (
            <div data-testid="add-mcp-tools" className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3.5">
              {groups.map((g, i) => (
                <div key={g.title} className={cn("flex items-center gap-4 py-3", i > 0 && "border-t border-[var(--eh-border-subtle)]")}>
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="text-list font-medium text-[var(--eh-text)]">{g.title}</span>
                    <span className="truncate text-caption text-[var(--eh-text-faint)]">
                      {g.tools.length > 3 ? `${g.tools.slice(0, 3).join(", ")} + ${g.tools.length - 3} more` : g.tools.join(", ")}
                    </span>
                  </span>
                  <div className="w-[120px] shrink-0">
                    <Select
                      options={PERMISSIONS}
                      value={perms[g.title] ?? g.permission}
                      onChange={(v) => setPerms((p) => ({ ...p, [g.title]: v }))}
                    />
                  </div>
                </div>
              ))}
            </div>
          ) : (
            <p className="text-caption text-[var(--eh-text-muted)]">You choose what each tool may do once your server can list them.</p>
          )}
        </>
      )}
    </Dialog>
  );
}
