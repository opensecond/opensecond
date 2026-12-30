import { useCallback, useEffect, useRef, useState } from "react";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { EngineSetupErrorCode, EngineSetupJob, EngineSetupStep, RunnerRow, SpaceView } from "@/api/types.ts";
import { Badge, Button, Icon, Select, cn, useToast, type IconName } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { SpaceChips } from "@/features/spaces/SpaceChips.tsx";

const POLL_MS = 1_200;
const MAX_POLL_FAILURES = 5;

const STEP_LOOK: Record<EngineSetupStep["state"], [IconName, string]> = {
  done: ["check-circle", "text-[var(--eh-success)]"],
  doing: ["loader", "animate-spin text-[var(--eh-text)]"],
  todo: ["circle", "text-[var(--eh-text-faint)]"],
  failed: ["x-circle", "text-[var(--eh-danger)]"],
  skipped: ["minus-circle", "text-[var(--eh-text-faint)]"],
};

const ENGINE_LABELS: Record<"codex" | "antigravity" | "claude", { product: string; cli: string }> = {
  codex: { product: "Codex", cli: "Codex CLI" },
  antigravity: { product: "Antigravity", cli: "Antigravity CLI (agy)" },
  claude: { product: "Claude", cli: "Claude Code" },
};

function errorHint(code?: EngineSetupErrorCode | null): string | null {
  switch (code) {
    case "device_auth_unavailable":
      return "This CLI build does not support device-code sign-in here. Update the CLI on that computer or use an API key.";
    case "login_timeout":
      return "The sign-in window timed out before completion. Start again to get a fresh link or code.";
    case "runner_unreachable":
      return "Could not reach that computer. Make sure it is online and try again.";
    case "unknown_space":
      return "One of the selected Spaces no longer exists. Pick an active Space and retry.";
    case "cli_not_found":
      return "The CLI binary was not found after setup. Check the device logs or install it manually.";
    default:
      return null;
  }
}

export interface EngineSignInPanelProps {
  engine: "codex" | "antigravity" | "claude";
  client: OpenSecondApiClient | null;
  isPreview?: boolean;
  spaces?: readonly SpaceView[];
  initialSpaceIds?: readonly number[];
  showSpacePicker?: boolean;
  onConnected: () => void;
  onFallbackApiKey?: () => void;
  onOpenDevices?: () => void;
  className?: string;
}

/** Guided CLI setup and sign-in panel shared by Connections and Onboarding for Codex, Antigravity, and Claude. */
export function EngineSignInPanel({
  engine,
  client,
  isPreview = false,
  spaces = [],
  initialSpaceIds,
  showSpacePicker = false,
  onConnected,
  onFallbackApiKey,
  onOpenDevices,
  className,
}: EngineSignInPanelProps) {
  const { pushToast } = useToast();
  const labels = ENGINE_LABELS[engine];
  const [runners, setRunners] = useState<RunnerRow[]>([]);
  const [runnersLoaded, setRunnersLoaded] = useState(isPreview);
  const [selectedMachine, setSelectedMachine] = useState<string>("");
  const [selectedSpaces, setSelectedSpaces] = useState<number[]>(() =>
    initialSpaceIds && initialSpaceIds.length > 0 ? [...initialSpaceIds] : [1],
  );
  const [job, setJob] = useState<EngineSetupJob | null>(null);
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copiedCode, setCopiedCode] = useState(false);
  const [pollTick, setPollTick] = useState(0);
  const failuresRef = useRef(0);
  const notifiedReadyRef = useRef(false);

  const loadRunners = useCallback(async () => {
    if (isPreview) {
      setRunnersLoaded(true);
      setRunners([{ name: "local", place: "This computer", source: "local", url: "", connected: true }]);
      setSelectedMachine((prev) => prev || "local");
      return;
    }
    if (!client) {
      setRunnersLoaded(true);
      return;
    }
    try {
      const page = await client.listRunners();
      const rows = Array.isArray(page?.runners) ? page.runners : [];
      setRunners(rows);
      const preferred = rows.find((r) => r.connected) ?? rows[0];
      setSelectedMachine((prev) => (prev && rows.some((r) => r.name === prev) ? prev : (preferred?.name ?? "")));
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not check available computers.");
    } finally {
      setRunnersLoaded(true);
    }
  }, [client, isPreview]);

  useEffect(() => {
    loadRunners().catch(() => undefined);
  }, [loadRunners]);

  const polling = job?.state === "running" || job?.state === "sign_in";

  useEffect(() => {
    if (!job || !polling || isPreview || !client) return undefined;
    let active = true;
    const timer = window.setTimeout(() => {
      client
        .getEngineSetup(job.machine, job.jobId)
        .then((next) => {
          if (!active) return;
          failuresRef.current = 0;
          setJob(next);
          setPollTick((t) => t + 1);
        })
        .catch((err: unknown) => {
          if (!active) return;
          failuresRef.current += 1;
          if (failuresRef.current >= MAX_POLL_FAILURES) {
            setError(err instanceof Error ? err.message : "Lost track of setup progress.");
          } else {
            setPollTick((t) => t + 1);
          }
        });
    }, POLL_MS);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [client, isPreview, job, pollTick, polling]);

  useEffect(() => {
    if (job?.state === "ready" && !notifiedReadyRef.current) {
      notifiedReadyRef.current = true;
      onConnected();
    }
  }, [job?.state, onConnected]);

  const toggleSpace = (spaceId: number) => {
    setSelectedSpaces((prev) => {
      if (prev.includes(spaceId)) {
        return prev.length > 1 ? prev.filter((id) => id !== spaceId) : prev;
      }
      return [...prev, spaceId];
    });
  };

  const startSetup = async () => {
    setError(null);
    failuresRef.current = 0;
    notifiedReadyRef.current = false;

    if (isPreview) {
      setJob({
        jobId: "preview-job",
        machine: selectedMachine || "local",
        deviceLabel: "This computer",
        engine,
        state: "ready",
        steps: [
          { id: "check", title: "Checking this computer", state: "done" },
          { id: "install", title: `Checking ${labels.cli}`, state: "done" },
          { id: "finish", title: `${labels.product} is ready`, state: "done" },
        ],
        startedAt: new Date().toISOString(),
        finishedAt: new Date().toISOString(),
      });
      return;
    }

    if (!client || !selectedMachine) return;
    setStarting(true);
    try {
      const request = showSpacePicker && selectedSpaces.length > 0 ? { engine, spaces: selectedSpaces } : { engine };
      const next = await client.startEngineSetup(selectedMachine, request);
      setJob(next);
      if (next.state === "sign_in" && next.signInUrl) {
        getDesktopBridge()
          .shell.openExternal(next.signInUrl)
          .catch(() => undefined);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : `Could not start ${labels.product} setup.`);
    } finally {
      setStarting(false);
    }
  };

  const copyCode = async (code: string) => {
    try {
      if (!navigator.clipboard?.writeText) throw new Error("Clipboard unavailable");
      await navigator.clipboard.writeText(code);
      setCopiedCode(true);
      window.setTimeout(() => setCopiedCode(false), 2_000);
      pushToast({ title: "Copied sign-in code", tone: "success" });
    } catch {
      pushToast({ title: "Copy failed — select the code manually", tone: "warn" });
    }
  };

  const hasRunners = runners.length > 0;
  const connectedRunners = runners.filter((r) => r.connected);
  const runnerOptions = runners.map((r) => ({
    value: r.name,
    label: `${r.place || r.name}${r.connected === false ? " (offline)" : ""}`,
  }));
  const hint = job?.state === "failed" ? errorHint(job.errorCode) : null;

  return (
    <div
      data-testid={`engine-signin-panel-${engine}`}
      data-state={job?.state ?? "idle"}
      className={cn(
        "flex flex-col gap-4 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-4",
        className,
      )}
    >
      {!runnersLoaded ? (
        <div className="flex items-center gap-2 text-list text-[var(--eh-text-muted)]">
          <Icon name="loader" className="h-4 w-4 animate-spin" />
          <span>Finding available computers…</span>
        </div>
      ) : !hasRunners && !isPreview ? (
        <div data-testid="engine-signin-no-runner" className="flex flex-col gap-3">
          <p className="text-list leading-[1.55] text-[var(--eh-text-muted)]">
            No computer is connected to run {labels.cli} yet. Connect this computer or a runner in Settings › Devices, or use an API key
            instead.
          </p>
          <div className="flex flex-wrap gap-2">
            {onOpenDevices && (
              <Button variant="primary" size="md" onClick={onOpenDevices}>
                Open Settings › Devices
              </Button>
            )}
            {onFallbackApiKey && (
              <Button variant="secondary" size="md" onClick={onFallbackApiKey}>
                Use an API key instead
              </Button>
            )}
          </div>
        </div>
      ) : (
        <>
          {!job && (
            <div className="flex flex-col gap-3">
              <p className="text-list leading-[1.55] text-[var(--eh-text-muted)]">
                OpenSecond sets up {labels.cli} and opens {labels.product}&apos;s sign-in page in your browser. Your credentials stay on
                that computer.
              </p>

              {runners.length > 1 && (
                <div className="flex flex-col gap-1.5">
                  <span className="text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Computer</span>
                  <Select options={runnerOptions} value={selectedMachine} onChange={setSelectedMachine} />
                </div>
              )}

              {showSpacePicker && (
                <SpaceChips
                  testId="engine-signin-spaces"
                  label="Bind account to Spaces"
                  spaces={spaces}
                  selected={selectedSpaces}
                  onToggle={toggleSpace}
                />
              )}

              {connectedRunners.length === 0 && (
                <p className="text-caption text-[var(--eh-text-faint)]">
                  The selected computer appears offline. Make sure it is running before starting setup.
                </p>
              )}
            </div>
          )}

          {job && (
            <ol aria-label="Setup steps" className="flex flex-col gap-1">
              {job.steps.map((step) => (
                <li
                  key={step.id}
                  data-state={step.state}
                  className={cn(
                    "flex items-start gap-2 rounded-[var(--eh-radius-sm)] px-1.5 py-1 text-caption leading-snug",
                    step.state === "todo" && "text-[var(--eh-text-faint)]",
                  )}
                >
                  <Icon name={STEP_LOOK[step.state][0]} className={cn("mt-0.5 h-3.5 w-3.5 shrink-0", STEP_LOOK[step.state][1])} />
                  <div className="min-w-0 flex-1">
                    <div className="text-[var(--eh-text)]">{step.title}</div>
                    {step.detail && <div className="text-micro text-[var(--eh-text-faint)]">{step.detail}</div>}
                  </div>
                </li>
              ))}
            </ol>
          )}

          {job?.state === "sign_in" && (
            <div
              data-testid="engine-signin-waiting"
              className="flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-3.5"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="text-list font-semibold text-[var(--eh-text)]">Finish signing in to {labels.product}</span>
                <Badge tone="neutral" dot>
                  Waiting
                </Badge>
              </div>
              {job.signInCode && (
                <div className="flex items-center justify-between gap-3 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-3 py-2">
                  <code
                    data-testid="engine-signin-code"
                    className="font-mono text-lead font-semibold tracking-[0.14em] text-[var(--eh-text)]"
                  >
                    {job.signInCode}
                  </code>
                  <Button
                    size="sm"
                    variant="secondary"
                    iconLeft={<Icon name={copiedCode ? "check" : "copy"} className="h-3.5 w-3.5" />}
                    onClick={() => {
                      copyCode(job.signInCode!).catch(() => undefined);
                    }}
                  >
                    {copiedCode ? "Copied" : "Copy code"}
                  </Button>
                </div>
              )}
              <p className="text-caption leading-[1.5] text-[var(--eh-text-muted)]">
                {job.message ||
                  (job.signInCode
                    ? `Enter this code on ${labels.product}'s sign-in page. This screen updates automatically when you finish.`
                    : `Complete sign-in in your browser. This screen updates automatically when you finish.`)}
              </p>
              {job.signInUrl && (
                <div className="flex flex-wrap gap-2">
                  <Button
                    variant="primary"
                    size="md"
                    data-testid="engine-signin-open-url"
                    iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      getDesktopBridge()
                        .shell.openExternal(job.signInUrl!)
                        .catch(() => undefined);
                    }}
                  >
                    Open sign-in page
                  </Button>
                </div>
              )}
            </div>
          )}

          {job?.state === "ready" && (
            <div data-testid="engine-signin-ready" className="flex items-center gap-2 text-list font-medium text-[var(--eh-text)]">
              <Icon name="check-circle" className="h-4 w-4 text-[var(--eh-success)]" />
              <span>{job.message || `${labels.product} is connected and ready.`}</span>
            </div>
          )}

          {(error || job?.state === "failed") && (
            <div
              role="status"
              data-testid="engine-signin-error"
              className="flex flex-col gap-1 rounded-[var(--eh-radius-sm)] border border-[var(--eh-danger)]/40 bg-[var(--eh-danger-soft)] px-3 py-2.5 text-caption text-[var(--eh-danger-text)]"
            >
              <span>{(job?.state === "failed" && job.message) || error || "Setup stopped."}</span>
              {hint && <span className="text-[var(--eh-text-muted)]">{hint}</span>}
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
            {onFallbackApiKey ? (
              <Button variant="ghost" size="sm" onClick={onFallbackApiKey}>
                Use an API key instead
              </Button>
            ) : (
              <span />
            )}
            {(!job || job.state === "failed") && (
              <Button
                variant="primary"
                size="lg"
                data-testid="engine-signin-start"
                loading={starting}
                disabled={starting || (!isPreview && !selectedMachine)}
                onClick={() => {
                  startSetup().catch(() => undefined);
                }}
              >
                {job?.state === "failed" ? "Try again" : `Sign in with ${labels.product}`}
              </Button>
            )}
            {job?.state === "running" && (
              <Badge tone="neutral">
                <Icon name="loader" className="mr-1.5 h-3 w-3 animate-spin" />
                Setting up…
              </Badge>
            )}
          </div>
        </>
      )}
    </div>
  );
}
