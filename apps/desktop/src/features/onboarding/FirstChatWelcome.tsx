import { useEffect, useMemo, useState, useSyncExternalStore, type ReactNode } from "react";
import type { DesktopRoute } from "@/app/routes.ts";
import type { OnboardingStateResponse, OnboardingStepId, OnboardingStepState, PairingCode } from "@/api/types.ts";
import { Button, Dialog, Icon, IconButton, LivingEmberMark, cn, useToast } from "@/design-system/index.ts";
import calendarLogo from "@/design-system/logos/googlecalendar.svg";
import gmailLogo from "@/design-system/logos/gmail.svg";
import notionLogo from "@/design-system/logos/notion.svg";
import slackLogo from "@/design-system/logos/slack.svg";
import { firstChatBrain, firstStepsDone, markFirstStep } from "@/features/onboarding/firstChat.ts";
import { PhoneHandoffArt, delay } from "@/features/onboarding/onboardingArt.tsx";
import { SettledInBanner } from "@/features/onboarding/SettledInBanner.tsx";
import { QrMatrixSvg } from "@/features/settings/QrMatrixSvg.tsx";
import { getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import { isTasksPluginEnabled, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface FirstChatWelcomeProps {
  /** Ends the First Chat: the room falls back to its usual greeting. */
  onDone: () => void;
  /** Puts the cursor in the composer. */
  onFocusComposer: () => void;
}

const CARD = "overflow-hidden rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)]";
const PILL_BTN =
  "inline-flex h-[30px] shrink-0 items-center rounded-full border border-[var(--eh-border-heavy)] px-3.5 text-caption font-semibold text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-surface-raised)]";
const PILL_PRIMARY =
  "inline-flex h-[30px] shrink-0 items-center rounded-full bg-[var(--eh-cta)] px-3.5 text-caption font-semibold text-[var(--eh-cta-fg)]";
const LINK =
  "text-caption text-[var(--eh-text-muted)] underline decoration-[var(--eh-border-heavy)] underline-offset-[3px] hover:text-[var(--eh-text)]";

function Bubble({ children, testId, when = "just now" }: { children: ReactNode; testId?: string; when?: string }) {
  return (
    <div data-testid={testId} className="ob-rise flex gap-3.5">
      <span className="flex h-[34px] w-[34px] shrink-0 items-center justify-center rounded-full border border-[var(--eh-border)] text-[var(--eh-text)]">
        <LivingEmberMark size={18} />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-2.5">
        <span className="flex items-baseline gap-2">
          <span className="text-list font-semibold text-[var(--eh-text)]">OpenSecond</span>
          <span className="text-caption text-[var(--eh-text-faint)]">{when}</span>
        </span>
        {children}
      </div>
    </div>
  );
}

function Mine({ children }: { children: ReactNode }) {
  return (
    <div className="ob-rise max-w-[70%] self-end rounded-[18px] bg-[var(--eh-surface-raised)] px-4 py-2.5 text-body text-[var(--eh-text)]">
      {children}
    </div>
  );
}

function Bar({ value, width }: { value: number; width: number }) {
  const clamped = Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0));
  return (
    <i className="block h-1 overflow-hidden rounded-full bg-[var(--eh-surface-raised)]" style={{ width }}>
      <s className="block h-full bg-[var(--eh-text)]" style={{ width: `${Math.round(clamped * 100)}%` }} />
    </i>
  );
}

function StepsPill({ done, total }: { done: number; total: number }) {
  return (
    <span className="inline-flex h-7 items-center gap-2 self-start rounded-full border border-[var(--eh-border)] px-3 text-caption text-[var(--eh-text-muted)]">
      First steps · {done} of {total}
      <Bar value={done / total} width={60} />
    </span>
  );
}

/** Short testid aliases preserved for preview compatibility with the canonical OnboardingStepId. */
const TEST_ID_ALIAS: Record<OnboardingStepId, string> = {
  connect_ai: "ai",
  connect_apps: "apps",
  first_task: "task",
  meet_agents: "agents",
  memory: "memory",
  hosting_devices: "devices",
  phone_app: "phone",
  spaces: "spaces",
  goals: "goals",
};

const TASK_OWNED_STEPS: ReadonlySet<OnboardingStepId> = new Set<OnboardingStepId>(["first_task", "goals"]);

const STEP_ROUTE: Partial<Record<OnboardingStepId, DesktopRoute>> = {
  connect_ai: { kind: "settings", pane: "account" },
  meet_agents: { kind: "settings", pane: "agents" },
  memory: { kind: "settings", pane: "aboutYou" },
  hosting_devices: { kind: "settings", pane: "devices" },
  spaces: { kind: "connections" },
  goals: { kind: "extension", routeId: TASKS_ROUTE_IDS.goals },
};

const PREVIEW_STEPS: readonly OnboardingStepState[] = [
  {
    id: "connect_ai",
    title: "Connect an AI",
    summary: "So I can think. Claude, ChatGPT or one on this computer",
    optional: false,
    status: "todo",
    liveDone: false,
    detail: "",
    canAck: false,
  },
  {
    id: "connect_apps",
    title: "Connect your apps",
    summary: "Email, calendar and chat, so I can read and act for you",
    optional: false,
    status: "todo",
    liveDone: false,
    detail: "",
    canAck: false,
  },
  {
    id: "first_task",
    title: "Give me a first task",
    summary: "I work on it in the background and tell you when I need you",
    optional: false,
    status: "todo",
    liveDone: false,
    detail: "",
    canAck: false,
  },
  {
    id: "meet_agents",
    title: "Meet your agents",
    summary: "Several helpers in one chat. Mention one to ask it directly",
    optional: false,
    status: "todo",
    liveDone: false,
    detail: "",
    canAck: true,
  },
  {
    id: "memory",
    title: "See what I remember",
    summary: "Facts about you and rules I learn. You can edit or forget any",
    optional: false,
    status: "todo",
    liveDone: false,
    detail: "",
    canAck: true,
  },
  {
    id: "hosting_devices",
    title: "Your server and devices",
    summary: "Where I run, and how to add another computer",
    optional: false,
    status: "todo",
    liveDone: false,
    detail: "",
    canAck: true,
  },
  {
    id: "phone_app",
    title: "Get the phone app",
    summary: "Approve things and chat from anywhere",
    optional: false,
    status: "todo",
    liveDone: false,
    detail: "",
    canAck: false,
  },
  {
    id: "spaces",
    title: "Split your life into spaces",
    summary: "Personal, and one for each job. Optional",
    optional: true,
    status: "todo",
    liveDone: false,
    detail: "",
    canAck: false,
  },
  {
    id: "goals",
    title: "Name what matters most",
    summary: "Up to 5 goals. I'll tell you when your week drifts away from one. Optional",
    optional: true,
    status: "todo",
    liveDone: false,
    detail: "",
    canAck: false,
  },
];

const APPS = [
  { id: "gmail", name: "Gmail", hint: "Read, sort and draft replies. Sends only with your OK", logo: gmailLogo },
  { id: "calendar", name: "Google Calendar", hint: "See your week, find free time, hold slots", logo: calendarLogo },
  { id: "slack", name: "Slack", hint: "Catch up on channels and pull out what needs you", logo: slackLogo },
  { id: "notion", name: "Notion", hint: "Search and update your notes", logo: notionLogo },
] as const;

/**
 * First Chat: the main room's empty state after onboarding.
 * On live servers, backed by the `opensecond-plugin-onboarding` First Steps API (`/api/onboarding/*`),
 * updating in real time on `onboarding_changed` SSE events and appending server-driven `MessageBlock` cards.
 * In preview mode (or older servers without `/api/onboarding`), preserves the calm interactive preview checklist.
 */
export function FirstChatWelcome({ onDone, onFocusComposer }: FirstChatWelcomeProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const live = useWorkspace((s) => s.connectionMode !== "preview");
  const client = useWorkspace((s) => s.getClient());
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const storeOnboarding = useWorkspace((s) => s.onboardingState);
  const onboardingVersion = useWorkspace((s) => s.onboardingVersion);
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const tasksEnabled = useMemo(() => {
    void kernelVersion;
    return isTasksPluginEnabled();
  }, [kernelVersion]);

  const [brain] = useState(firstChatBrain);
  const [localDone, setLocalDone] = useState(() => new Set<string>([...firstStepsDone(), ...(brain ? ["ai"] : [])]));
  const [remoteState, setRemoteState] = useState<OnboardingStateResponse | null>(storeOnboarding);
  const [busyStep, setBusyStep] = useState<string | null>(null);
  const [open, setOpen] = useState<"apps" | "task" | null>(null);
  const [pairing, setPairing] = useState<PairingCode | null>(null);
  const [phoneOpen, setPhoneOpen] = useState(false);

  useEffect(() => {
    if (storeOnboarding && Array.isArray(storeOnboarding.steps)) {
      setRemoteState(storeOnboarding);
    }
  }, [storeOnboarding]);

  // Fetch live onboarding state on mount and whenever `onboarding_changed` SSE arrives.
  useEffect(() => {
    if (!live || !client || typeof client.getOnboarding !== "function") return undefined;
    let active = true;
    client
      .getOnboarding()
      .then((res) => {
        if (!active || !res || !Array.isArray(res.steps)) return;
        setRemoteState(res);
        store.getState().setOnboardingState(res);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [client, live, onboardingVersion, store]);

  const useServerState = Boolean(live && client && remoteState && Array.isArray(remoteState.steps));

  const go = (route: DesktopRoute) => store.getState().navigate(route);

  const openPhoneFallback = async () => {
    setPhoneOpen(true);
    try {
      setPairing(client && live ? await client.mintPairingCode() : { ok: true, code: "PAIR-2048", expires: "" });
    } catch (err) {
      setPhoneOpen(false);
      pushToast({ title: err instanceof Error ? err.message : "Could not generate a pairing code", tone: "danger" });
    }
  };

  const handleDismiss = async () => {
    if (useServerState && client) {
      try {
        const next = await client.dismissOnboarding();
        setRemoteState(next);
        store.getState().setOnboardingState(next);
      } catch {
        // Still allow dismissing locally if server request fails.
      }
    }
    onDone();
  };

  const handleStepAction = async (stepId: OnboardingStepId, action: "ack" | "skip" | "reset") => {
    if (!useServerState || !client) return;
    setBusyStep(`${stepId}:${action}`);
    try {
      const next = await client.applyOnboardingStepAction(stepId, action);
      setRemoteState(next);
      store.getState().setOnboardingState(next);
    } catch (err) {
      pushToast({ title: "Could not update step", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setBusyStep(null);
    }
  };

  const runStep = async (step: OnboardingStepState) => {
    if (useServerState && client) {
      setBusyStep(step.id);
      try {
        const res = await client.openOnboardingStep(step.id);
        const added = [res.userMessage, res.assistantMessage].filter((m): m is NonNullable<typeof m> => Boolean(m));
        if (added.length > 0) {
          store.getState().appendRoomMessages(1, added);
        }
        if (res.state) {
          setRemoteState(res.state);
          store.getState().setOnboardingState(res.state);
        }
        if (res.mode === "guided_prompt") {
          onFocusComposer();
        }
      } catch (err) {
        pushToast({ title: "Could not open step", description: err instanceof Error ? err.message : undefined, tone: "danger" });
      } finally {
        setBusyStep(null);
      }
      return;
    }

    const alias = TEST_ID_ALIAS[step.id];
    markFirstStep(alias);
    setLocalDone((d) => new Set(d).add(alias));
    const route = step.id === "goals" && !tasksEnabled ? undefined : STEP_ROUTE[step.id];
    if (route) return go(route);
    if (step.id === "phone_app") {
      openPhoneFallback().catch(() => undefined);
      return;
    }
    if (step.id === "first_task" && !tasksEnabled) {
      onFocusComposer();
      return;
    }
    setOpen(step.id === "connect_apps" ? "apps" : "task");
    if (step.id === "first_task") onFocusComposer();
  };

  const rawSteps: readonly OnboardingStepState[] = useServerState ? remoteState!.steps : PREVIEW_STEPS;
  const steps: readonly OnboardingStepState[] = tasksEnabled ? rawSteps : rawSteps.filter((s) => !TASK_OWNED_STEPS.has(s.id));
  const total = useServerState ? (tasksEnabled ? remoteState!.totalCount || steps.length : steps.length) : steps.length;
  const doneCount = useServerState
    ? tasksEnabled
      ? remoteState!.doneCount
      : steps.filter((s) => s.status === "done").length
    : steps.filter((s) => localDone.has(TEST_ID_ALIAS[s.id])).length;
  const nextId = useServerState
    ? remoteState!.nextStepId && (tasksEnabled || !TASK_OWNED_STEPS.has(remoteState!.nextStepId))
      ? remoteState!.nextStepId
      : steps.find((s) => s.status === "todo")?.id
    : steps.find((s) => !localDone.has(TEST_ID_ALIAS[s.id]))?.id;

  const qrValue =
    pairing?.link ??
    (pairing ? `opensecond://connect?code=${encodeURIComponent(pairing.code)}&server=${encodeURIComponent(activeUrl ?? "")}` : "");

  return (
    <>
      <SettledInBanner />
      <div data-testid="first-chat-welcome" className="ob-mono relative mb-8 flex flex-col gap-[22px]">
        <IconButton
          aria-label="Dismiss welcome"
          data-testid="first-chat-dismiss"
          size="sm"
          variant="ghost"
          className="absolute top-0 right-0"
          icon={<Icon name="x" className="h-3.5 w-3.5" />}
          onClick={() => {
            handleDismiss().catch(() => undefined);
          }}
        />
        <Bubble>
          <h1
            data-testid="first-chat-brain"
            className="font-display text-screen-title leading-[1.2] font-semibold tracking-[-0.025em] text-[var(--eh-text)]"
          >
            {brain ? `Hi, I'm ready. ${brain} is connected.` : "Hi, I'm ready."}
          </h1>
          <p className="text-body leading-[1.6] text-[var(--eh-text-muted)]">
            I run on this computer and work for you in the background. Here are a few first steps, so I can actually help. Pick any, or just
            ask me something.
          </p>
          <div data-testid="first-steps" className={`${CARD} mt-1.5`}>
            <div className="flex items-center gap-3 border-b border-[var(--eh-border-subtle)] px-4 py-3 text-caption text-[var(--eh-text-faint)]">
              <b className="text-list font-semibold text-[var(--eh-text)]">First steps</b>
              <span>
                {doneCount} of {total} done
              </span>
              <span className="ml-auto">
                <Bar value={doneCount / total} width={120} />
              </span>
            </div>
            {steps.map((step, i) => {
              const alias = TEST_ID_ALIAS[step.id];
              const isDone = useServerState ? step.status === "done" : localDone.has(alias);
              const isSkipped = useServerState && step.status === "skipped";
              const isNext = step.id === nextId;
              return (
                <div
                  key={step.id}
                  style={delay(80 + i * 30)}
                  className={cn(
                    "flex items-center gap-3 px-4 py-[7px] transition-colors",
                    i > 0 && "border-t border-[var(--eh-border-subtle)]",
                    isNext && "bg-[var(--eh-surface-raised)]",
                  )}
                >
                  <button
                    type="button"
                    data-testid={`first-step-${alias}`}
                    data-done={isDone || undefined}
                    data-status={useServerState ? step.status : isDone ? "done" : "todo"}
                    disabled={busyStep === step.id}
                    onClick={() => {
                      runStep(step).catch(() => undefined);
                    }}
                    className="flex min-w-0 flex-1 items-center gap-3 text-left hover:opacity-90"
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
                      <small className="text-caption text-[var(--eh-text-faint)]">
                        {useServerState && step.detail ? step.detail : step.summary}
                      </small>
                    </span>
                    {step.id === "connect_apps" && !isDone && (
                      <span className="flex gap-1.5">
                        {APPS.slice(0, 3).map((a) => (
                          <img key={a.id} src={a.logo} alt="" className="h-[18px] w-[18px]" />
                        ))}
                      </span>
                    )}
                    {!isDone && !isSkipped && (
                      <span className={`text-caption font-medium ${isNext ? "text-[var(--eh-text)]" : "text-[var(--eh-text-muted)]"}`}>
                        {isNext ? "Start ›" : "›"}
                      </span>
                    )}
                  </button>
                  {useServerState && (
                    <div className="flex shrink-0 items-center gap-1.5">
                      {step.canAck && !isDone && (
                        <button
                          type="button"
                          data-testid={`first-step-ack-${alias}`}
                          disabled={busyStep !== null}
                          onClick={() => {
                            handleStepAction(step.id, "ack").catch(() => undefined);
                          }}
                          className="rounded-full border border-[var(--eh-border)] px-2.5 py-0.5 text-micro text-[var(--eh-text)] hover:bg-[var(--eh-surface-raised)]"
                        >
                          Got it
                        </button>
                      )}
                      {!isDone && !isSkipped && (
                        <button
                          type="button"
                          data-testid={`first-step-skip-${alias}`}
                          disabled={busyStep !== null}
                          onClick={() => {
                            handleStepAction(step.id, "skip").catch(() => undefined);
                          }}
                          className="text-micro text-[var(--eh-text-faint)] hover:text-[var(--eh-text)]"
                        >
                          Skip
                        </button>
                      )}
                      {isSkipped && (
                        <button
                          type="button"
                          data-testid={`first-step-reset-${alias}`}
                          disabled={busyStep !== null}
                          onClick={() => {
                            handleStepAction(step.id, "reset").catch(() => undefined);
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
        </Bubble>

        {!useServerState && open === "apps" && (
          <>
            <Mine>Connect my apps</Mine>
            <Bubble testId="first-chat-apps">
              <p className="text-body leading-[1.6] text-[var(--eh-text-muted)]">
                Start with the ones you use every day. I only read what you allow, and I ask before I send or change anything.
              </p>
              <div className={CARD}>
                {APPS.map((app, i) => (
                  <div key={app.id} className={`flex items-center gap-3 px-4 py-3 ${i ? "border-t border-[var(--eh-border-subtle)]" : ""}`}>
                    <img src={app.logo} alt="" className="h-[22px] w-[22px] shrink-0" />
                    <span className="flex min-w-0 flex-1 flex-col">
                      <b className="text-list font-semibold text-[var(--eh-text)]">{app.name}</b>
                      <small className="text-caption text-[var(--eh-text-faint)]">{app.hint}</small>
                    </span>
                    <button
                      type="button"
                      data-testid={`first-chat-connect-${app.id}`}
                      className={i ? PILL_BTN : PILL_PRIMARY}
                      onClick={() => go({ kind: "connections" })}
                    >
                      Connect
                    </button>
                  </div>
                ))}
              </div>
              <span className="flex items-center gap-3.5">
                <button type="button" className={LINK} onClick={() => go({ kind: "connections" })}>
                  Browse all apps
                </button>
                <button type="button" className={LINK} onClick={() => go({ kind: "connections" })}>
                  Have two Gmail accounts? Add both
                </button>
              </span>
              <StepsPill done={doneCount} total={total} />
            </Bubble>
          </>
        )}

        {!useServerState && open === "task" && (
          <Bubble testId="first-chat-task">
            <p className="text-body leading-[1.6] text-[var(--eh-text-muted)]">
              What&apos;s one thing you&apos;d like off your plate this week?
            </p>
            <div className={`${CARD} flex flex-col gap-2 px-4 py-3.5`}>
              <b className="text-list font-semibold text-[var(--eh-text)]">How tasks work</b>
              <ul className="flex flex-col text-caption leading-[1.6] text-[var(--eh-text-muted)]">
                <li>
                  • <b className="text-[var(--eh-text)]">Working:</b> I keep going, even if you close the app.
                </li>
                <li>
                  • <b className="text-[var(--eh-text)]">Needs you:</b> before I book or pay, I stop and ask. It shows up in Needs you and
                  on your phone.
                </li>
                <li>
                  • <b className="text-[var(--eh-text)]">Done:</b> you get the result here, with what I did.
                </li>
              </ul>
            </div>
            <StepsPill done={doneCount} total={total} />
          </Bubble>
        )}

        <Dialog open={phoneOpen} onOpenChange={setPhoneOpen} size="sm" title="Connect your phone" data-testid="first-chat-phone-dialog">
          <div className="ob-mono flex flex-col items-center gap-3 py-2 text-center">
            <PhoneHandoffArt />
            <p className="text-caption text-[var(--eh-text-muted)]">Scan with the OpenSecond app to reach this computer from anywhere.</p>
            {pairing ? (
              <>
                <QrMatrixSvg value={qrValue} sizePx={168} label="Phone pairing QR" />
                <span
                  data-testid="first-chat-pair-code"
                  className="font-mono text-body font-semibold tracking-widest text-[var(--eh-text)]"
                >
                  {pairing.code}
                </span>
              </>
            ) : (
              <Icon name="loader" className="h-5 w-5 animate-spin text-[var(--eh-text-muted)]" />
            )}
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                setPhoneOpen(false);
                go({ kind: "settings", pane: "devices" });
              }}
            >
              More in Settings › Devices
            </Button>
          </div>
        </Dialog>
      </div>
    </>
  );
}
