import { Suspense, isValidElement, lazy, useState, type ReactNode } from "react";
import type {
  AccountPickerBlock,
  AgentsIntroBlock,
  ConnectAppsBlock,
  DecisionCardBlock,
  DelegationGroupBlock,
  FirstStepsBlock,
  HostingChoicesBlock,
  HowTasksWorkBlock,
  IncidentReportBlock,
  IssueCardBlock,
  IssueDuplicateBlock,
  IssueListBlock,
  MemoryIntroBlock,
  MessageBlock,
  OnboardingStepId,
  OnboardingStepState,
  PhonePairQrBlock,
} from "@/api/types.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import { Badge, Button, Icon, LogoTile, cn, useToast } from "@/design-system/index.ts";
import { AccountPickerCard } from "./AccountPickerCard.tsx";
import { DecisionBlockCard } from "./DecisionBlockCard.tsx";
import { DelegationGroupCard } from "./DelegationGroupCard.tsx";
import { SecondOpinionCard, type SecondOpinionBlock } from "./multiAgent/SecondOpinionBlock.tsx";
import { ActionPromptCard, BotHatchedCard, SpawnedThreadCard } from "./Phase3InlineBlocks.tsx";
import { markForConnector } from "@/features/connections/connectorMarks.ts";
import { QrMatrixSvg } from "@/features/settings/QrMatrixSvg.tsx";
import { PluginErrorBoundary } from "@/plugins/PluginErrorBoundary.tsx";
import { resolveDesktopKernelMessageBlockRenderer } from "@/plugins/kernelRef.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { openThreadInPane } from "./sidebar/openThread.ts";

const LazyIncidentReportCard = lazy(() => import("./IncidentReportCard.tsx").then((m) => ({ default: m.IncidentReportCard })));
const LazyIssueCardBlockView = lazy(() => import("@/features/issues/IssueBlocks.tsx").then((m) => ({ default: m.IssueCardBlockView })));
const LazyIssueListBlockView = lazy(() => import("@/features/issues/IssueBlocks.tsx").then((m) => ({ default: m.IssueListBlockView })));
const LazyIssueDuplicateBlockView = lazy(() =>
  import("@/features/issues/IssueBlocks.tsx").then((m) => ({ default: m.IssueDuplicateBlockView })),
);

const CARD = "overflow-hidden rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)]";
const PILL_BTN =
  "inline-flex h-[30px] shrink-0 items-center rounded-full border border-[var(--eh-border-heavy)] px-3.5 text-caption font-semibold text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-surface-raised)]";
const PILL_PRIMARY =
  "inline-flex h-[30px] shrink-0 items-center rounded-full bg-[var(--eh-cta)] px-3.5 text-caption font-semibold text-[var(--eh-cta-fg)]";

function Bar({ value, width }: { value: number; width: number }) {
  const clamped = Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0));
  return (
    <i className="block h-1 overflow-hidden rounded-full bg-[var(--eh-surface-raised)]" style={{ width }}>
      <s className="block h-full bg-[var(--eh-text)]" style={{ width: `${Math.round(clamped * 100)}%` }} />
    </i>
  );
}

function FirstStepsCard({ block, roomId }: { block: FirstStepsBlock; roomId: number }) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const liveState = useWorkspace((s) => s.onboardingState);
  const { pushToast } = useToast();
  const [busyStep, setBusyStep] = useState<string | null>(null);
  const [dismissing, setDismissing] = useState(false);

  const effective = liveState ?? block;
  const steps: readonly OnboardingStepState[] = liveState?.steps ?? block.steps;
  const total = effective.totalCount || steps.length || 9;
  const doneCount = effective.doneCount;

  const openStep = async (stepId: OnboardingStepId) => {
    if (!client) return;
    setBusyStep(stepId);
    try {
      const res = await client.openOnboardingStep(stepId);
      const added = [res.userMessage, res.assistantMessage].filter((m): m is NonNullable<typeof m> => Boolean(m));
      if (added.length > 0) store.getState().appendRoomMessages(roomId, added);
      if (res.state) store.getState().setOnboardingState(res.state);
    } catch (err) {
      pushToast({ title: "Could not open step", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setBusyStep(null);
    }
  };

  const applyAction = async (stepId: OnboardingStepId, action: "ack" | "skip" | "reset") => {
    if (!client) return;
    setBusyStep(`${stepId}:${action}`);
    try {
      const next = await client.applyOnboardingStepAction(stepId, action);
      store.getState().setOnboardingState(next);
    } catch (err) {
      pushToast({ title: "Could not update step", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setBusyStep(null);
    }
  };

  const dismiss = async () => {
    if (!client) return;
    setDismissing(true);
    try {
      const next = await client.dismissOnboarding();
      store.getState().setOnboardingState(next);
    } catch (err) {
      pushToast({ title: "Could not dismiss checklist", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setDismissing(false);
    }
  };

  return (
    <div data-testid="message-block-first-steps" className={CARD}>
      <div className="flex flex-wrap items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3 text-caption text-[var(--eh-text-faint)]">
        <b className="text-list font-semibold text-[var(--eh-text)]">First steps</b>
        <span>
          {doneCount} of {total} done
        </span>
        <span className="ml-auto flex items-center gap-3">
          <Bar value={doneCount / total} width={110} />
          {!effective.dismissed && client && (
            <button
              type="button"
              data-testid="block-first-steps-dismiss"
              disabled={dismissing}
              onClick={() => {
                dismiss().catch(() => undefined);
              }}
              className="text-caption text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
            >
              Dismiss
            </button>
          )}
        </span>
      </div>
      {steps.map((step, i) => {
        const isDone = step.status === "done";
        const isSkipped = step.status === "skipped";
        const isNext = !effective.dismissed && effective.nextStepId === step.id;
        return (
          <div
            key={step.id}
            data-testid={`block-first-step-${step.id}`}
            data-status={step.status}
            className={cn(
              "flex items-center gap-3 px-4 py-2.5 transition-colors",
              i > 0 && "border-t border-[var(--eh-border-subtle)]",
              isNext && "bg-[var(--eh-surface-raised)]",
            )}
          >
            <button
              type="button"
              disabled={!client || busyStep === step.id}
              onClick={() => {
                openStep(step.id).catch(() => undefined);
              }}
              className="flex min-w-0 flex-1 items-center gap-3 text-left"
            >
              <span
                className={cn(
                  "flex h-[18px] w-[18px] shrink-0 items-center justify-center rounded-full border-[1.5px]",
                  isDone
                    ? "border-[var(--eh-text)] bg-[var(--eh-text)] text-[var(--eh-bg)]"
                    : isSkipped
                      ? "border-[var(--eh-border)] text-[var(--eh-text-faint)]"
                      : "border-[var(--eh-border-heavy)]",
                )}
              >
                {isDone && <Icon name="check" className="h-3 w-3" />}
                {isSkipped && <Icon name="minus" className="h-2.5 w-2.5" />}
              </span>
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="flex flex-wrap items-center gap-1.5">
                  <b
                    className={cn(
                      "text-list",
                      isDone
                        ? "font-medium text-[var(--eh-text-faint)] line-through"
                        : isSkipped
                          ? "font-medium text-[var(--eh-text-faint)]"
                          : isNext
                            ? "font-semibold text-[var(--eh-text)]"
                            : "font-medium text-[var(--eh-text)]",
                    )}
                  >
                    {step.title}
                  </b>
                  {step.optional && <span className="text-micro text-[var(--eh-text-faint)]">Optional</span>}
                </span>
                <small className="text-caption text-[var(--eh-text-faint)]">{step.detail || step.summary}</small>
              </span>
            </button>
            {client && (
              <div className="flex shrink-0 items-center gap-1.5">
                {step.canAck && !isDone && (
                  <button
                    type="button"
                    data-testid={`block-step-ack-${step.id}`}
                    disabled={busyStep !== null}
                    onClick={() => {
                      applyAction(step.id, "ack").catch(() => undefined);
                    }}
                    className="rounded-full border border-[var(--eh-border)] px-2.5 py-0.5 text-micro text-[var(--eh-text)] hover:bg-[var(--eh-surface-raised)]"
                  >
                    Got it
                  </button>
                )}
                {!isDone && !isSkipped && (
                  <button
                    type="button"
                    data-testid={`block-step-skip-${step.id}`}
                    disabled={busyStep !== null}
                    onClick={() => {
                      applyAction(step.id, "skip").catch(() => undefined);
                    }}
                    className="text-micro text-[var(--eh-text-faint)] hover:text-[var(--eh-text)]"
                  >
                    Skip
                  </button>
                )}
                {isSkipped && (
                  <button
                    type="button"
                    data-testid={`block-step-reset-${step.id}`}
                    disabled={busyStep !== null}
                    onClick={() => {
                      applyAction(step.id, "reset").catch(() => undefined);
                    }}
                    className="text-micro text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                  >
                    Undo
                  </button>
                )}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

function ConnectAppsCard({ block, onNavigate }: { block: ConnectAppsBlock; onNavigate: (route: DesktopRoute) => void }) {
  return (
    <div data-testid="message-block-connect-apps" className={CARD}>
      <div className="flex items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-4 py-3 text-caption">
        <b className="text-list font-semibold text-[var(--eh-text)]">Connect your apps</b>
        <span className="text-[var(--eh-text-faint)]">
          {block.connectedCount} connected · {block.catalogTotalCount} in catalog
        </span>
      </div>
      {block.featured.map((app, i) => {
        const mark = markForConnector(app.id, "app");
        return (
          <div
            key={app.id}
            data-testid={`block-connector-${app.id}`}
            className={cn("flex items-center gap-3 px-4 py-3", i > 0 && "border-t border-[var(--eh-border-subtle)]")}
          >
            <LogoTile src={mark.logo} mono={mark.mono} size="xs">
              {mark.icon ? <Icon name={mark.icon} className="h-4 w-4" /> : undefined}
            </LogoTile>
            <span className="flex min-w-0 flex-1 flex-col">
              <b className="text-list font-semibold text-[var(--eh-text)]">{app.title}</b>
              <small className="text-caption text-[var(--eh-text-faint)]">{app.description}</small>
            </span>
            {app.connected ? (
              <Badge tone="success" dot>
                Connected
              </Badge>
            ) : (
              <button type="button" className={i === 0 ? PILL_PRIMARY : PILL_BTN} onClick={() => onNavigate({ kind: "connections" })}>
                Connect
              </button>
            )}
          </div>
        );
      })}
      <div className="border-t border-[var(--eh-border-subtle)] px-4 py-2.5">
        <button
          type="button"
          className="text-caption text-[var(--eh-text-muted)] underline decoration-[var(--eh-border-heavy)] underline-offset-[3px] hover:text-[var(--eh-text)]"
          onClick={() => onNavigate({ kind: "connections" })}
        >
          Browse all apps in Connections
        </button>
      </div>
    </div>
  );
}

function AgentsIntroCard({ block, onNavigate }: { block: AgentsIntroBlock; onNavigate: (route: DesktopRoute) => void }) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const stepDone = useWorkspace((s) => s.onboardingState?.steps.find((st) => st.id === "meet_agents")?.status === "done");
  const { pushToast } = useToast();
  const [ackedLocal, setAckedLocal] = useState(block.acknowledged);
  const acked = ackedLocal || Boolean(stepDone);
  const [busy, setBusy] = useState(false);

  const ack = async () => {
    if (!client) return;
    setBusy(true);
    try {
      const next = await client.applyOnboardingStepAction("meet_agents", "ack");
      store.getState().setOnboardingState(next);
      setAckedLocal(true);
    } catch (err) {
      pushToast({ title: "Could not acknowledge step", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div data-testid="message-block-agents-intro" className={CARD}>
      <div className="flex items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-4 py-3">
        <b className="text-list font-semibold text-[var(--eh-text)]">Meet your agents</b>
        <span className="text-caption text-[var(--eh-text-faint)]">{block.customAgentsCount} custom</span>
      </div>
      <div className="flex flex-col gap-3 px-4 py-3.5">
        {block.highlights.length > 0 && (
          <ul className="flex flex-col gap-1 text-caption leading-[1.55] text-[var(--eh-text-muted)]">
            {block.highlights.map((h) => (
              <li key={h}>• {h}</li>
            ))}
          </ul>
        )}
        {block.examples.length > 0 && (
          <div className="divide-y divide-[var(--eh-border-subtle)] rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)]">
            {block.examples.map((ex) => (
              <div key={ex.name} className="px-3 py-2 text-caption">
                <div className="font-semibold text-[var(--eh-text)]">
                  {ex.name} <span className="font-normal text-[var(--eh-text-faint)]">· {ex.role}</span>
                </div>
                <div className="text-[var(--eh-text-muted)]">{ex.summary}</div>
              </div>
            ))}
          </div>
        )}
        <div className="flex flex-wrap items-center gap-2 pt-0.5">
          <Button variant="secondary" size="sm" onClick={() => onNavigate({ kind: "settings", pane: "agents" })}>
            Open Agents
          </Button>
          {client && !acked && (
            <Button
              variant="primary"
              size="sm"
              loading={busy}
              onClick={() => {
                ack().catch(() => undefined);
              }}
            >
              Got it
            </Button>
          )}
          {acked && <Badge tone="success">Reviewed</Badge>}
        </div>
      </div>
    </div>
  );
}

function MemoryIntroCard({ block, onNavigate }: { block: MemoryIntroBlock; onNavigate: (route: DesktopRoute) => void }) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const stepDone = useWorkspace((s) => s.onboardingState?.steps.find((st) => st.id === "memory")?.status === "done");
  const { pushToast } = useToast();
  const [ackedLocal, setAckedLocal] = useState(block.acknowledged);
  const acked = ackedLocal || Boolean(stepDone);
  const [busy, setBusy] = useState(false);

  const ack = async () => {
    if (!client) return;
    setBusy(true);
    try {
      const next = await client.applyOnboardingStepAction("memory", "ack");
      store.getState().setOnboardingState(next);
      setAckedLocal(true);
    } catch (err) {
      pushToast({ title: "Could not acknowledge step", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div data-testid="message-block-memory-intro" className={CARD}>
      <div className="flex items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-4 py-3">
        <b className="text-list font-semibold text-[var(--eh-text)]">Memory layers</b>
        <span className="text-caption text-[var(--eh-text-faint)]">
          {block.factsCount} facts · {block.rulesCount} rules
        </span>
      </div>
      <div className="flex flex-col gap-3 px-4 py-3.5">
        <div className="divide-y divide-[var(--eh-border-subtle)] rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)]">
          {block.layers.map((layer) => (
            <div key={layer.title} className="px-3 py-2 text-caption">
              <div className="font-semibold text-[var(--eh-text)]">{layer.title}</div>
              <div className="text-[var(--eh-text-muted)]">{layer.summary}</div>
            </div>
          ))}
        </div>
        <div className="flex flex-wrap items-center gap-2 pt-0.5">
          <Button variant="secondary" size="sm" onClick={() => onNavigate({ kind: "settings", pane: "aboutYou" })}>
            Open Memory
          </Button>
          {client && !acked && (
            <Button
              variant="primary"
              size="sm"
              loading={busy}
              onClick={() => {
                ack().catch(() => undefined);
              }}
            >
              Got it
            </Button>
          )}
          {acked && <Badge tone="success">Reviewed</Badge>}
        </div>
      </div>
    </div>
  );
}

function HostingChoicesCard({
  block,
  onNavigate,
  onOpenExternal,
}: {
  block: HostingChoicesBlock;
  onNavigate: (route: DesktopRoute) => void;
  onOpenExternal: (url: string) => void;
}) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const stepDone = useWorkspace((s) => s.onboardingState?.steps.find((st) => st.id === "hosting_devices")?.status === "done");
  const { pushToast } = useToast();
  const [ackedLocal, setAckedLocal] = useState(false);
  const acked = ackedLocal || Boolean(stepDone);
  const [busy, setBusy] = useState(false);

  const ack = async () => {
    if (!client) return;
    setBusy(true);
    try {
      const next = await client.applyOnboardingStepAction("hosting_devices", "ack");
      store.getState().setOnboardingState(next);
      setAckedLocal(true);
    } catch (err) {
      pushToast({ title: "Could not acknowledge step", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div data-testid="message-block-hosting-choices" className={CARD}>
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-4 py-3">
        <b className="text-list font-semibold text-[var(--eh-text)]">Hosting &amp; devices</b>
        <span className="text-caption text-[var(--eh-text-faint)]">
          {block.pairedDevicesCount} devices · {block.pairedMachinesCount} machines ·{" "}
          {block.remoteReachable ? "Remote ready" : "Local only"}
        </span>
      </div>
      <div className="flex flex-col gap-3 px-4 py-3.5">
        <div className="divide-y divide-[var(--eh-border-subtle)] rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)]">
          {block.options.map((opt) => (
            <div key={opt.mode} className="flex items-start justify-between gap-3 px-3 py-2.5 text-caption">
              <div>
                <div className="flex flex-wrap items-center gap-1.5 font-semibold text-[var(--eh-text)]">
                  {opt.title}
                  {opt.current && <Badge tone="neutral">Current</Badge>}
                  {!opt.available && <span className="text-micro font-normal text-[var(--eh-text-faint)]">Unavailable</span>}
                </div>
                <div className="mt-0.5 text-[var(--eh-text-muted)]">{opt.summary}</div>
              </div>
              {opt.url && (
                <button
                  type="button"
                  onClick={() => onOpenExternal(opt.url!)}
                  className="shrink-0 text-caption text-[var(--eh-text-muted)] underline hover:text-[var(--eh-text)]"
                >
                  Learn more
                </button>
              )}
            </div>
          ))}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="secondary" size="sm" onClick={() => onNavigate({ kind: "settings", pane: "devices" })}>
            Open Devices
          </Button>
          {client && !acked && (
            <Button
              variant="primary"
              size="sm"
              loading={busy}
              onClick={() => {
                ack().catch(() => undefined);
              }}
            >
              Got it
            </Button>
          )}
          {acked && <Badge tone="success">Reviewed</Badge>}
        </div>
      </div>
    </div>
  );
}

function PhonePairQrCard({
  block,
  roomId,
  onNavigate,
}: {
  block: PhonePairQrBlock;
  roomId: number;
  onNavigate: (route: DesktopRoute) => void;
}) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();
  const [copied, setCopied] = useState(false);
  const [refreshing, setRefreshing] = useState(false);

  const copyCode = async () => {
    if (!block.code) return;
    try {
      await navigator.clipboard?.writeText(block.code);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2_000);
    } catch {
      pushToast({ title: "Copy failed", tone: "warn" });
    }
  };

  const regenerate = async () => {
    if (!client) return;
    setRefreshing(true);
    try {
      const res = await client.openOnboardingStep("phone_app");
      const added = [res.userMessage, res.assistantMessage].filter((m): m is NonNullable<typeof m> => Boolean(m));
      if (added.length > 0) store.getState().appendRoomMessages(roomId, added);
      if (res.state) store.getState().setOnboardingState(res.state);
    } catch (err) {
      pushToast({ title: "Could not refresh pairing code", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setRefreshing(false);
    }
  };

  const qrValue = block.link || block.code || "";

  return (
    <div data-testid="message-block-phone-pair-qr" className={CARD}>
      <div className="flex items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-4 py-3">
        <b className="text-list font-semibold text-[var(--eh-text)]">Pair your phone</b>
        {block.mobilePaired && (
          <Badge tone="success" dot>
            Paired
          </Badge>
        )}
      </div>
      <div className="flex flex-col items-center gap-3 px-4 py-4 text-center">
        {qrValue && <QrMatrixSvg value={qrValue} sizePx={156} label="Phone pairing QR" />}
        {block.code && (
          <div className="flex items-center gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3 py-1.5">
            <code data-testid="block-phone-pair-code" className="font-mono text-body font-semibold tracking-widest text-[var(--eh-text)]">
              {block.code}
            </code>
            <Button
              size="sm"
              variant="ghost"
              iconLeft={<Icon name={copied ? "check" : "copy"} className="h-3.5 w-3.5" />}
              onClick={() => {
                copyCode().catch(() => undefined);
              }}
            >
              {copied ? "Copied" : "Copy"}
            </Button>
          </div>
        )}
        {block.note && <p className="max-w-[360px] text-caption text-[var(--eh-text-muted)]">{block.note}</p>}
        <div className="flex flex-wrap justify-center gap-2">
          {client && (
            <Button
              variant="secondary"
              size="sm"
              loading={refreshing}
              onClick={() => {
                regenerate().catch(() => undefined);
              }}
            >
              Generate fresh code
            </Button>
          )}
          <Button variant="ghost" size="sm" onClick={() => onNavigate({ kind: "settings", pane: "devices" })}>
            Devices settings
          </Button>
        </div>
      </div>
    </div>
  );
}

function HowTasksWorkCard({ block, roomId }: { block: HowTasksWorkBlock; roomId: number }) {
  const store = useWorkspaceStoreApi();
  return (
    <div data-testid="message-block-how-tasks-work" className={CARD}>
      <div className="flex items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-4 py-3">
        <b className="text-list font-semibold text-[var(--eh-text)]">How threads work</b>
        {typeof block.taskId === "number" && (
          <button
            type="button"
            onClick={() => openThreadInPane(store, { kind: "task", taskId: block.taskId!, roomId })}
            className="text-caption text-[var(--eh-text-muted)] underline hover:text-[var(--eh-text)]"
          >
            {block.taskTitle || `Thread #${block.taskId}`}
          </button>
        )}
      </div>
      <ul className="flex flex-col gap-2 px-4 py-3.5 text-caption leading-[1.55] text-[var(--eh-text-muted)]">
        {block.pillars.map((p) => (
          <li key={p.title}>
            <b className="text-[var(--eh-text)]">{p.title}:</b> {p.summary}
          </li>
        ))}
      </ul>
    </div>
  );
}

export interface DesktopMessageBlockRendererContext {
  readonly block: MessageBlock;
  readonly index: number;
  readonly roomId: number;
  readonly messageId?: number;
  readonly messageText?: string;
  readonly onDecisionAnswered?: () => void;
  readonly onReportAgain?: (block: IncidentReportBlock) => void;
  readonly onNavigate: (route: DesktopRoute) => void;
  readonly onOpenExternal: (url: string) => void;
}

export type DesktopMessageBlockRenderer = (ctx: DesktopMessageBlockRendererContext) => ReactNode;

const desktopMessageBlockRenderers = new Map<string, DesktopMessageBlockRenderer>();

/** Registers a pluggable renderer for a message block `kind`. Returns an unregister function. */
export function registerDesktopMessageBlockRenderer(kind: string, renderer: DesktopMessageBlockRenderer): () => void {
  desktopMessageBlockRenderers.set(kind, renderer);
  return () => {
    if (desktopMessageBlockRenderers.get(kind) === renderer) {
      desktopMessageBlockRenderers.delete(kind);
    }
  };
}

/** Returns the registered pluggable renderer for a message block `kind`, if any. */
export function getDesktopMessageBlockRenderer(kind: string): DesktopMessageBlockRenderer | undefined {
  return desktopMessageBlockRenderers.get(kind);
}

registerDesktopMessageBlockRenderer("first_steps", ({ block, index, roomId }) => (
  <FirstStepsCard key={`${block.kind}-${index}`} block={block.payload as FirstStepsBlock} roomId={roomId} />
));
registerDesktopMessageBlockRenderer("connect_apps", ({ block, index, onNavigate }) => (
  <ConnectAppsCard key={`${block.kind}-${index}`} block={block.payload as ConnectAppsBlock} onNavigate={onNavigate} />
));
registerDesktopMessageBlockRenderer("agents_intro", ({ block, index, onNavigate }) => (
  <AgentsIntroCard key={`${block.kind}-${index}`} block={block.payload as AgentsIntroBlock} onNavigate={onNavigate} />
));
registerDesktopMessageBlockRenderer("memory_intro", ({ block, index, onNavigate }) => (
  <MemoryIntroCard key={`${block.kind}-${index}`} block={block.payload as MemoryIntroBlock} onNavigate={onNavigate} />
));
registerDesktopMessageBlockRenderer("hosting_choices", ({ block, index, onNavigate, onOpenExternal }) => (
  <HostingChoicesCard
    key={`${block.kind}-${index}`}
    block={block.payload as HostingChoicesBlock}
    onNavigate={onNavigate}
    onOpenExternal={onOpenExternal}
  />
));
registerDesktopMessageBlockRenderer("phone_pair_qr", ({ block, index, roomId, onNavigate }) => (
  <PhonePairQrCard key={`${block.kind}-${index}`} block={block.payload as PhonePairQrBlock} roomId={roomId} onNavigate={onNavigate} />
));
registerDesktopMessageBlockRenderer("how_tasks_work", ({ block, index, roomId }) => (
  <HowTasksWorkCard key={`${block.kind}-${index}`} block={block.payload as HowTasksWorkBlock} roomId={roomId} />
));
registerDesktopMessageBlockRenderer("incident_report", ({ block, onReportAgain }) => (
  <Suspense key={`${block.kind}-${(block.payload as IncidentReportBlock).reportId}`} fallback={null}>
    <LazyIncidentReportCard block={block.payload as IncidentReportBlock} onReportAgain={onReportAgain} />
  </Suspense>
));
registerDesktopMessageBlockRenderer("issue_card", ({ block, index, roomId }) => (
  <Suspense key={`${block.kind}-${(block.payload as IssueCardBlock).taskId}-${index}`} fallback={null}>
    <LazyIssueCardBlockView block={block.payload as IssueCardBlock} roomId={roomId} />
  </Suspense>
));
registerDesktopMessageBlockRenderer("issue_list", ({ block, index, roomId }) => (
  <Suspense key={`${block.kind}-${index}`} fallback={null}>
    <LazyIssueListBlockView block={block.payload as IssueListBlock} roomId={roomId} />
  </Suspense>
));
registerDesktopMessageBlockRenderer("issue_duplicate", ({ block, index, messageId, roomId }) => (
  <Suspense key={`${block.kind}-${messageId ?? index}`} fallback={null}>
    <LazyIssueDuplicateBlockView messageId={messageId ?? 0} block={block.payload as IssueDuplicateBlock} roomId={roomId} />
  </Suspense>
));

export interface MessageBlocksProps {
  blocks: readonly MessageBlock[];
  roomId: number;
  messageId?: number;
  messageText?: string;
  onDecisionAnswered?: () => void;
  onReportAgain?: (block: IncidentReportBlock) => void;
  onNavigate: (route: DesktopRoute) => void;
  onOpenExternal: (url: string) => void;
}

function isRenderableReactNode(value: unknown): value is ReactNode {
  if (value === null || value === undefined || typeof value === "boolean" || typeof value === "string" || typeof value === "number") {
    return true;
  }
  if (isValidElement(value)) return true;
  return Array.isArray(value) && value.every(isRenderableReactNode);
}

/** Renders structured interactive `MessageBlock` cards attached to an assistant turn. Unknown kinds are ignored cleanly. */
export function MessageBlocks({
  blocks,
  roomId,
  messageId,
  messageText,
  onDecisionAnswered,
  onReportAgain,
  onNavigate,
  onOpenExternal,
}: MessageBlocksProps) {
  return (
    <div data-testid="message-blocks" className="flex flex-col gap-2.5 pt-1">
      {blocks.map((block, idx) => {
        const ctx: DesktopMessageBlockRendererContext = {
          block,
          index: idx,
          roomId,
          messageId,
          messageText,
          onDecisionAnswered,
          onReportAgain,
          onNavigate,
          onOpenExternal,
        };
        const registered = getDesktopMessageBlockRenderer(block.kind);
        if (registered) {
          return registered(ctx);
        }
        const kernelRenderer = resolveDesktopKernelMessageBlockRenderer(block.kind);
        if (kernelRenderer) {
          try {
            const rendered = kernelRenderer(block, ctx);
            if (!isRenderableReactNode(rendered)) return null;
            return (
              <PluginErrorBoundary
                key={`${block.kind}-${idx}`}
                pluginId={block.kind}
                pluginName={block.kind}
                slotId={`message-block-${idx}`}
              >
                {rendered}
              </PluginErrorBoundary>
            );
          } catch {
            return null;
          }
        }
        switch (block.kind) {
          case "account_picker":
            return <AccountPickerCard key={`${block.kind}-${idx}`} block={block.payload as AccountPickerBlock} />;
          case "decision":
            return (
              <DecisionBlockCard
                key={`${block.kind}-${(block.payload as DecisionCardBlock).askId ?? idx}`}
                block={block.payload as DecisionCardBlock}
                messageText={messageText}
                roomId={roomId}
                onDecisionAnswered={onDecisionAnswered}
              />
            );
          case "delegation_group":
            return <DelegationGroupCard key={`${block.kind}-${idx}`} block={block.payload as DelegationGroupBlock} roomId={roomId} />;
          case "second_opinion":
            return <SecondOpinionCard key={`${block.kind}-${idx}`} block={block.payload as SecondOpinionBlock} roomId={roomId} />;
          case "action_prompt":
            return <ActionPromptCard key={`${block.kind}-${idx}`} payload={block.payload} messageId={messageId} />;
          case "spawned_thread":
            return <SpawnedThreadCard key={`${block.kind}-${idx}`} payload={block.payload} onNavigate={onNavigate} />;
          case "bot_hatched":
            return <BotHatchedCard key={`${block.kind}-${idx}`} payload={block.payload} onNavigate={onNavigate} />;
          case "ops_report_receipt":
            return null;
          default:
            return null;
        }
      })}
    </div>
  );
}
