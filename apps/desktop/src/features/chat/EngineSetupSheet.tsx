import { useEffect, useMemo, useRef, useState } from "react";
import type { EngineSetupJob, EngineSetupStep, SetupEngine, UnavailableModel } from "@/api/types.ts";
import { Button, Dialog, Icon, type IconName, cn } from "@/design-system/index.ts";
import { setupEngineFor } from "@/features/providers/providerModel.ts";
import { loadProviders, useProviders } from "@/features/providers/providersStore.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const POLL_MS = 1200;
const PREVIEW_STEP_MS = 4000;
const MAX_POLL_FAILURES = 5;
const ENGINE_NAME: Record<SetupEngine, string> = {
  acp: "Gemini",
  claude: "Claude",
  codex: "Codex",
  antigravity: "Antigravity",
};

const STEP_LOOK: Record<EngineSetupStep["state"], [IconName, string]> = {
  done: ["check-circle", "text-[var(--eh-success)]"],
  doing: ["loader", "animate-spin text-[var(--eh-text)]"],
  todo: ["circle", "text-[var(--eh-text-faint)]"],
  failed: ["x-circle", "text-[var(--eh-danger)]"],
  skipped: ["minus-circle", "text-[var(--eh-text-faint)]"],
};

function errText(err: unknown): string {
  return err instanceof Error ? err.message : "Something went wrong. Try again.";
}

/** Preview Mode: a job that walks through its steps on a timer, with no hut behind it. */
function previewJob(device: string, engine: SetupEngine, startedMs: number): EngineSetupJob {
  const titles = [
    `Checking ${device}`,
    `Installing ${engine === "claude" ? "Claude Code" : engine === "codex" ? "Codex CLI" : engine === "antigravity" ? "Antigravity CLI" : "Gemini CLI"}`,
    "Configuring device",
    "Verifying",
    "Ready",
  ];
  const at = 1 + Math.floor((Date.now() - startedMs) / PREVIEW_STEP_MS);
  const ready = at >= titles.length - 1;
  return {
    jobId: "preview",
    machine: "preview",
    deviceLabel: device,
    engine,
    state: ready ? "ready" : "running",
    steps: titles.map((title, i) => ({
      id: String(i),
      title,
      state: ready || i < at ? "done" : i === at ? "doing" : "todo",
    })),
    startedAt: new Date(startedMs).toISOString(),
  };
}

export interface EngineSetupSheetProps {
  roomId: number;
  item: UnavailableModel;
  onClose: () => void;
}

/** Guided setup for a model whose engine is missing on a device: installs it for the owner and shows each step live. */
export function EngineSetupSheet({ roomId, item, onClose }: EngineSetupSheetProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const providersSource = useMemo(() => ({ client, preview }), [client, preview]);
  const providers = useProviders(providersSource);
  useEffect(() => loadProviders(providersSource), [providersSource]);
  const engine = setupEngineFor(item, providers.page);
  const name = ENGINE_NAME[engine];
  const device = item.deviceLabel ?? "this device";
  const [job, setJob] = useState<EngineSetupJob | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState<"start" | "switch" | null>(null);
  const [tick, setTick] = useState(0);
  const failures = useRef(0);
  const previewStart = useRef(0);

  const polling = job?.state === "running" || job?.state === "sign_in";
  useEffect(() => {
    if (!job || !polling) return undefined;
    let live = true;
    const timer = setTimeout(() => {
      const next = preview
        ? Promise.resolve(previewJob(device, engine, previewStart.current))
        : client
          ? client.getEngineSetup(job.machine, job.jobId)
          : Promise.reject(new Error("Connect to OpenSecond to finish setting up."));
      next
        .then((j) => {
          if (!live) return;
          failures.current = 0;
          setJob(j);
          setTick((t) => t + 1);
        })
        .catch((err: unknown) => {
          if (!live) return;
          failures.current += 1;
          if (failures.current >= MAX_POLL_FAILURES) setError(errText(err));
          else setTick((t) => t + 1);
        });
    }, POLL_MS);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [client, device, engine, job, polling, preview, tick]);

  const ready = job?.state === "ready";
  useEffect(() => {
    if (ready)
      store
        .getState()
        .loadRuntimeDetails(roomId)
        .catch(() => undefined);
  }, [ready, roomId, store]);

  /** Runs one owner action, showing its error in the sheet. */
  const run = (what: "start" | "switch", action: () => Promise<void>) => {
    setPending(what);
    setError(null);
    action()
      .catch((err: unknown) => setError(errText(err)))
      .finally(() => setPending(null));
  };

  const start = () =>
    run("start", async () => {
      failures.current = 0;
      if (preview) {
        previewStart.current = Date.now();
        setJob(previewJob(device, engine, previewStart.current));
      } else if (client && item.machine) {
        setJob(await client.startEngineSetup(item.machine, engine));
      } else {
        throw new Error("Connect to OpenSecond to set this up.");
      }
    });

  const switchToFallback = (machine: string) =>
    run("switch", async () => {
      const target = store.getState().runtime.target?.target;
      await store.getState().setRoomTarget(roomId, { target: { machine, cwd: typeof target === "object" ? target.cwd : "." } });
      onClose();
    });

  const fallback = item.fallbackMachine && !ready && (
    <Button variant="secondary" loading={pending === "switch"} onClick={() => switchToFallback(item.fallbackMachine!)}>
      Use {item.fallbackLabel ?? item.fallbackMachine} instead
    </Button>
  );

  const signInUrl = job?.state === "sign_in" ? job.signInUrl : null;
  const retry = job?.state === "failed" || Boolean(error && job);
  const busy = !ready && !signInUrl && (pending === "start" || (polling && !retry));
  const primary = (
    <Button
      variant="primary"
      loading={busy}
      disabled={busy || (!preview && !item.machine && !ready)}
      onClick={() => {
        if (ready) onClose();
        else if (signInUrl)
          getDesktopBridge()
            .shell.openExternal(signInUrl)
            .catch(() => undefined);
        else start();
      }}
    >
      {ready ? "Done" : signInUrl ? "Sign in" : retry ? "Try again" : polling ? "Setting up…" : "Set up automatically"}
    </Button>
  );

  const note: [IconName, string, string] | null = ready
    ? ["check-circle", "text-[var(--eh-success)]", job?.message || `${name} is ready on ${device}. You can pick it now.`]
    : job?.state === "sign_in"
      ? ["info", "text-[var(--eh-text-muted)]", job.message || `Sign in to ${name} in your browser to finish. This updates by itself.`]
      : job?.state === "failed" || error
        ? ["alert-circle", "text-[var(--eh-danger-text)]", (job?.state === "failed" && job.message) || error || "Setup stopped."]
        : null;

  return (
    <Dialog
      open
      size="sm"
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={item.why || `${name} isn't set up on ${device} yet`}
      description={`Ember can install and configure it automatically — you won't need a terminal.`}
      footer={
        <>
          {fallback}
          {primary}
        </>
      }
    >
      <div data-testid="engine-setup-sheet" data-state={job?.state ?? "idle"} className="flex flex-col gap-3">
        {job && (
          <ol aria-label="Setup steps" className="flex flex-col gap-1">
            {job.steps.map(({ id, state, title, detail }) => (
              <li
                key={id}
                data-state={state}
                className={cn(
                  "flex gap-2 px-1.5 py-1 text-caption leading-snug",
                  state === "todo" && "text-[var(--eh-text-muted)] opacity-70",
                )}
              >
                <Icon name={STEP_LOOK[state][0]} className={cn("mt-0.5 h-3.5 w-3.5 shrink-0", STEP_LOOK[state][1])} />
                <div>
                  {title}
                  {detail && <div className="text-micro text-[var(--eh-text-faint)]">{detail}</div>}
                </div>
              </li>
            ))}
          </ol>
        )}
        {note && (
          <p role="status" className={cn("flex gap-1.5 text-caption leading-snug", note[1])}>
            <Icon name={note[0]} className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{note[2]}</span>
          </p>
        )}
      </div>
    </Dialog>
  );
}

export default EngineSetupSheet;
