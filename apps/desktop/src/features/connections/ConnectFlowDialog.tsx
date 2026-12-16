import { useEffect, useState } from "react";
import { Button, Dialog, Icon, LogoTile, OsMark, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import type { DirectoryEntry } from "./directory.ts";
import { PermissionRow, permissionLabel } from "./PermissionRow.tsx";
import { connectPlan, type ToolPermission } from "./serverStubs.ts";

type Step = "choose" | "sign-in" | "connected" | "handed-off";

function Steps({ on }: { on: number }) {
  return (
    <div className="mb-6 flex gap-1.5" aria-hidden>
      {[1, 2, 3].map((n) => (
        <i key={n} className={cn("h-[3px] flex-1 rounded-full", n <= on ? "bg-[var(--eh-text)]" : "bg-[var(--eh-border)]")} />
      ))}
    </div>
  );
}

/**
 * B1–B3 · Connect an app: choose what the assistant may do, sign in on the app's own page, then what it found. Signing
 * in and finding things need the server (`serverStubs.ts`): in preview the flow plays out as drawn; on a real server it
 * hands the setup to the assistant in Main chat after step 1, and never claims the app is connected.
 */
export function ConnectFlowDialog({ entry, onClose }: { entry: DirectoryEntry | null; onClose: () => void }) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const [step, setStep] = useState<Step>("choose");
  const [perms, setPerms] = useState<Record<string, ToolPermission>>({});
  const [busy, setBusy] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const plan = entry ? connectPlan(entry) : null;

  useEffect(() => {
    setStep("choose");
    setPerms({});
    setBusy(false);
  }, [entry?.id]);

  // Preview: the sample sign-in finishes on its own, as "this window updates on its own" promises.
  useEffect(() => {
    if (step !== "sign-in") return;
    const t = window.setTimeout(() => setStep("connected"), 2500);
    return () => window.clearTimeout(t);
  }, [step, attempt]);

  if (!entry || !plan) return null;
  const choice = (title: string, fallback: ToolPermission) => perms[title] ?? fallback;

  const handOff = async () => {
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

  const mark = <LogoTile src={entry.mark.logo} mono={entry.mark.mono} size="row" />;

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} size="lg" className="max-w-[560px]" data-testid="connect-flow">
      {step === "choose" && (
        <div data-testid="connect-step-choose">
          <Steps on={1} />
          <div className="flex items-center gap-3.5">
            {mark}
            <div>
              <h2 className="text-page-title font-semibold tracking-[-0.01em]">Connect {entry.name}</h2>
              <p className="mt-0.5 text-caption text-[var(--eh-text-faint)]">Step 1 of 3 · choose what your assistant may do</p>
            </div>
          </div>
          <p className="mt-4 mb-1.5 text-list leading-[1.6] text-[var(--eh-text-muted)]">
            You can change this any time. Anything set to Ask me shows up in Needs you first.
          </p>
          {plan.abilities.map((a, i) => (
            <PermissionRow
              key={a.title}
              first={i === 0}
              title={a.title}
              detail={a.detail}
              value={choice(a.title, a.permission)}
              onChange={(v) => setPerms((p) => ({ ...p, [a.title]: v }))}
            />
          ))}
          <div className="mt-6 flex items-center gap-2.5">
            <span className="flex-1 text-caption text-[var(--eh-text-faint)]">
              {isPreview ? `Next: sign in on your ${entry.name} page` : "Next: your assistant sets it up in Main chat"}
            </span>
            <Button variant="ghost" size="lg" onClick={onClose}>
              Cancel
            </Button>
            <Button
              variant="primary"
              size="lg"
              data-testid="connect-continue"
              disabled={busy}
              onClick={() => {
                if (isPreview) setStep("sign-in");
                else handOff().catch(() => undefined);
              }}
            >
              Continue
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
            <LogoTile src={entry.mark.logo} mono={entry.mark.mono} size="lg" />
          </div>
          <h2 className="mt-[18px] text-page-title font-semibold tracking-[-0.01em]">Sign in on {entry.name}</h2>
          <p className="mx-auto mt-2 max-w-[420px] text-list leading-[1.6] text-[var(--eh-text-muted)]">
            We opened your {entry.name} sign-in page in the browser. Sign in there and approve OpenSecond. This window updates on its own.
          </p>
          <p className="mx-auto mt-[18px] w-max rounded-full bg-[var(--eh-surface-raised)] px-3.5 py-[7px] text-caption text-[var(--eh-text-muted)]">
            {plan.signInHost} · waiting for you
          </p>
          <div className="mt-6 flex justify-center gap-2.5">
            <Button variant="ghost" size="lg" onClick={() => setStep("choose")}>
              Back
            </Button>
            <Button variant="secondary" size="lg" onClick={() => setAttempt((n) => n + 1)}>
              Open the page again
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
          <h2 className="mt-[18px] text-card-title font-semibold tracking-[-0.02em]">{entry.name} is connected</h2>
          <p className="mt-2 text-list leading-[1.6] text-[var(--eh-text-muted)]">{plan.found}</p>
          <p className="mt-[22px] mb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Try asking</p>
          <div className="flex flex-col gap-2">
            {plan.tryAsking.map((q) => (
              <span key={q} className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] px-3.5 py-[11px] text-list">
                “{q}”
              </span>
            ))}
          </div>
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
            <h2 className="text-page-title font-semibold tracking-[-0.01em]">Your assistant is connecting {entry.name}</h2>
          </div>
          <p className="mt-3 text-list leading-[1.6] text-[var(--eh-text-muted)]">
            Follow along in Main chat. It asks you to sign in on {entry.name}'s own page, and keeps to what you chose here.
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
