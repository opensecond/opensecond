import { useEffect, useRef, useState } from "react";
import { ApiError, apiErrorCode, isMissingRoute } from "@/api/client.ts";
import type { TeammateImportResult } from "@/api/types.ts";
import { parseTeammateImport, teammateImportCode } from "@/app/routes.ts";
import { Button, Dialog, Icon, Input, TEAMMATE_ROLES, TeammateAvatar, useToast, type TeammateRole } from "@/design-system/index.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** A teammate's name from its slug, until the server says otherwise: `product-friend` → "Product Friend". */
export function teammateNameFromSlug(slug: string): string {
  return slug
    .split("-")
    .filter(Boolean)
    .map((w) => w.charAt(0).toUpperCase() + w.slice(1))
    .join(" ");
}

/** Which of the cast a teammate is drawn as: the same one for the same name, every time. */
export function teammateRoleFor(slug: string): TeammateRole {
  let h = 0;
  for (const ch of slug) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  return TEAMMATE_ROLES[h % TEAMMATE_ROLES.length]!;
}

export type ImportProblem = "offline" | "outdated" | "unknown" | "failed";

/**
 * What went wrong, in words someone can act on. No server (or a dropped one) is "offline"; a server without the
 * teammates route (404/405 without an error code) is "outdated"; a 404 with a code means it doesn't know this teammate.
 */
export function describeImportProblem(err: unknown, name: string): { kind: ImportProblem; message: string } {
  if (err instanceof ApiError) {
    if (err.status === 404 && apiErrorCode(err)) {
      return { kind: "unknown", message: `Your server doesn't know a teammate called ${name}. Check the code and try again.` };
    }
    if (isMissingRoute(err)) {
      return {
        kind: "outdated",
        message: "Your server can't import teammates yet. Update OpenSecond on your server, then import again; the code will still work.",
      };
    }
    if (err.status === 0 || err.status === 502 || err.status === 503 || err.status === 504) {
      return { kind: "offline", message: `Your server isn't answering. ${name} will be ready to import when it's back.` };
    }
    return { kind: "failed", message: err.message || `${name} couldn't join your team. Try again.` };
  }
  if (err instanceof TypeError || (err instanceof Error && err.name === "AbortError")) {
    return { kind: "offline", message: `Your server isn't answering. ${name} will be ready to import when it's back.` };
  }
  return { kind: "failed", message: `${name} couldn't join your team. Try again.` };
}

/**
 * The Import teammate window. It opens from a website Import link (`opensecond://import/teammate/<slug>`) already
 * filled in, or from the workspace menu for someone to paste an import code (`opensecond:teammate/<slug>`). It sends
 * the teammate's name to the server, which looks up the rest; offline, or on a server that isn't updated yet, it says so
 * and keeps the code.
 */
export function ImportTeammateDialog() {
  const store = useWorkspaceStoreApi();
  const pending = useWorkspace((s) => s.teammateImport);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();
  const inputRef = useRef<HTMLInputElement | null>(null);

  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<{ kind: ImportProblem; message: string } | null>(null);

  const open = pending !== null;
  useEffect(() => {
    if (!pending) return;
    setCode(pending.code);
    setProblem(null);
    setBusy(false);
    // The window focuses its first control; an empty field is what someone came to paste into.
    const t = setTimeout(() => {
      if (!pending.code) inputRef.current?.focus();
    }, 10);
    return () => clearTimeout(t);
  }, [pending]);

  const slug = parseTeammateImport(code, { allowBareSlug: true });
  const name = slug ? teammateNameFromSlug(slug) : "";
  const reachable = connectionMode === "live" || connectionMode === "fallback";
  const showInvalid = code.trim().length > 0 && !slug;

  const close = () => store.getState().closeTeammateImport();

  const doImport = async () => {
    if (!slug || busy) return;
    const client = store.getState().getClient();
    if (!client || !reachable) {
      setProblem({
        kind: "offline",
        message:
          connectionMode === "preview"
            ? "This is a preview. Connect to your server to import teammates."
            : `You're offline. ${name} will be ready to import when OpenSecond can reach your server.`,
      });
      return;
    }
    setBusy(true);
    setProblem(null);
    let result: TeammateImportResult;
    try {
      result = await client.importTeammate(slug);
    } catch (err) {
      setProblem(describeImportProblem(err, name));
      setBusy(false);
      return;
    }
    setBusy(false);
    const joined = result?.teammate?.name?.trim() || name;
    pushToast({
      tone: "success",
      title: result?.existing ? `${joined} is already on your team` : `${joined} joined your team`,
    });
    close();
    const room = result?.teammate?.room;
    if (typeof room === "number" && room > 0) store.getState().selectRoom(room);
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) close();
      }}
      size="sm"
      title="Import a teammate"
      description="Paste an import code from a teammate's page, or open its Import link."
      data-testid="import-teammate-dialog"
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            Cancel
          </Button>
          <Button
            variant="primary"
            data-testid="import-teammate-submit"
            disabled={!slug}
            loading={busy}
            onClick={() => {
              fireAndForget(doImport());
            }}
          >
            {problem ? "Try again" : "Import"}
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          fireAndForget(doImport());
        }}
      >
        <Input
          ref={inputRef}
          data-testid="import-teammate-code"
          aria-label="Import code"
          placeholder={teammateImportCode("product-friend")}
          value={code}
          spellCheck={false}
          autoComplete="off"
          onChange={(e) => {
            setCode(e.target.value);
            setProblem(null);
          }}
          error={showInvalid ? "That isn't an import code. It looks like opensecond:teammate/product-friend." : undefined}
        />

        {slug && (
          <div
            data-testid="import-teammate-preview"
            className="flex items-center gap-3 rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-sidebar-bg)] px-3 py-2.5"
          >
            <TeammateAvatar role={teammateRoleFor(slug)} state={busy ? "working" : "idle"} size={40} decorative />
            <div className="flex min-w-0 flex-col">
              <span className="truncate text-list font-semibold text-[var(--eh-text)]">{name}</span>
              <span className="truncate text-caption text-[var(--eh-text-muted)]">
                Your server looks up its recipe and adds it to your team.
              </span>
            </div>
          </div>
        )}

        {problem && (
          <div
            role="status"
            data-testid="import-teammate-problem"
            data-problem={problem.kind}
            className="flex items-start gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-control-fill)] px-3 py-2 text-caption text-[var(--eh-text-muted)]"
          >
            <Icon
              name={problem.kind === "offline" ? "wifi-off" : problem.kind === "outdated" ? "refresh" : "info"}
              aria-hidden="true"
              className="mt-px h-3.5 w-3.5 shrink-0"
            />
            <span>{problem.message}</span>
          </div>
        )}
      </form>
    </Dialog>
  );
}
