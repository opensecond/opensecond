import { useState, type ReactNode } from "react";
import type { DesktopRoute } from "@/app/routes.ts";
import type { PairingCode } from "@/api/types.ts";
import { Button, Dialog, Icon, IconButton, LivingEmberMark, useToast } from "@/design-system/index.ts";
import calendarLogo from "@/design-system/logos/googlecalendar.svg";
import gmailLogo from "@/design-system/logos/gmail.svg";
import notionLogo from "@/design-system/logos/notion.svg";
import slackLogo from "@/design-system/logos/slack.svg";
import { firstChatBrain, firstStepsDone, markFirstStep } from "@/features/onboarding/firstChat.ts";
import { PhoneHandoffArt, delay } from "@/features/onboarding/onboardingArt.tsx";
import { QrMatrixSvg } from "@/features/settings/QrMatrixSvg.tsx";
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
  return (
    <i className="block h-1 overflow-hidden rounded-full bg-[var(--eh-surface-raised)]" style={{ width }}>
      <s className="block h-full bg-[var(--eh-text)]" style={{ width: `${Math.round(value * 100)}%` }} />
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

type StepId = "ai" | "apps" | "task" | "agents" | "memory" | "devices" | "phone" | "spaces" | "goals";

const STEPS: readonly { id: StepId; title: string; hint: string; route?: DesktopRoute }[] = [
  {
    id: "ai",
    title: "Connect an AI",
    hint: "So I can think. Claude, ChatGPT or one on this computer",
    route: { kind: "settings", pane: "account" },
  },
  { id: "apps", title: "Connect your apps", hint: "Email, calendar and chat, so I can read and act for you" },
  { id: "task", title: "Give me a first task", hint: "I work on it in the background and tell you when I need you" },
  {
    id: "agents",
    title: "Meet your agents",
    hint: "Several helpers in one chat. Mention one to ask it directly",
    route: { kind: "settings", pane: "agents" },
  },
  {
    id: "memory",
    title: "See what I remember",
    hint: "Facts about you and rules I learn. You can edit or forget any",
    route: { kind: "settings", pane: "aboutYou" },
  },
  {
    id: "devices",
    title: "Your server and devices",
    hint: "Where I run, and how to add another computer",
    route: { kind: "settings", pane: "devices" },
  },
  { id: "phone", title: "Get the phone app", hint: "Approve things and chat from anywhere" },
  { id: "spaces", title: "Split your life into spaces", hint: "Personal, and one for each job. Optional", route: { kind: "connections" } },
  {
    id: "goals",
    title: "Name what matters most",
    hint: "Up to 5 goals. I'll tell you when your week drifts away from one. Optional",
    route: { kind: "goals" },
  },
];

const APPS = [
  { id: "gmail", name: "Gmail", hint: "Read, sort and draft replies. Sends only with your OK", logo: gmailLogo },
  { id: "calendar", name: "Google Calendar", hint: "See your week, find free time, hold slots", logo: calendarLogo },
  { id: "slack", name: "Slack", hint: "Catch up on channels and pull out what needs you", logo: slackLogo },
  { id: "notion", name: "Notion", hint: "Search and update your notes", logo: notionLogo },
] as const;

/**
 * First Chat: the main room's empty state after onboarding. OpenSecond greets the person with a First steps checklist;
 * each step answers inline (apps, first task) or opens the page that does it. It ends once the person sends a message
 * or dismisses it.
 */
export function FirstChatWelcome({ onDone, onFocusComposer }: FirstChatWelcomeProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const live = useWorkspace((s) => s.connectionMode !== "preview");
  const activeUrl = useWorkspace((s) => s.activeUrl);

  const [brain] = useState(firstChatBrain);
  const [done, setDone] = useState(() => new Set<string>([...firstStepsDone(), ...(brain ? ["ai"] : [])]));
  const [open, setOpen] = useState<"apps" | "task" | null>(null);
  const [pairing, setPairing] = useState<PairingCode | null>(null);
  const [phoneOpen, setPhoneOpen] = useState(false);

  const finish = (id: StepId) => {
    markFirstStep(id);
    setDone((d) => new Set(d).add(id));
  };
  const go = (route: DesktopRoute) => store.getState().navigate(route);

  const openPhone = async () => {
    setPhoneOpen(true);
    const client = store.getState().getClient();
    try {
      setPairing(client && live ? await client.mintPairingCode() : { ok: true, code: "PAIR-2048", expires: "" });
    } catch (err) {
      setPhoneOpen(false);
      pushToast({ title: err instanceof Error ? err.message : "Could not generate a pairing code", tone: "danger" });
    }
  };

  const run = (step: (typeof STEPS)[number]) => {
    finish(step.id);
    if (step.route) return go(step.route);
    if (step.id === "phone") return void openPhone().catch(() => undefined);
    setOpen(step.id === "apps" ? "apps" : "task");
    if (step.id === "task") onFocusComposer();
  };

  const total = STEPS.length;
  const next = STEPS.find((s) => !done.has(s.id))?.id;
  const qrValue =
    pairing?.link ??
    (pairing ? `opensecond://connect?code=${encodeURIComponent(pairing.code)}&server=${encodeURIComponent(activeUrl ?? "")}` : "");

  return (
    <div data-testid="first-chat-welcome" className="ob-mono relative mb-8 flex flex-col gap-[22px]">
      <IconButton
        aria-label="Dismiss welcome"
        data-testid="first-chat-dismiss"
        size="sm"
        variant="ghost"
        className="absolute top-0 right-0"
        icon={<Icon name="x" className="h-3.5 w-3.5" />}
        onClick={onDone}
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
              {done.size} of {total} done
            </span>
            <span className="ml-auto">
              <Bar value={done.size / total} width={120} />
            </span>
          </div>
          {STEPS.map((step, i) => {
            const isDone = done.has(step.id);
            const isNext = step.id === next;
            return (
              <button
                key={step.id}
                type="button"
                data-testid={`first-step-${step.id}`}
                data-done={isDone || undefined}
                onClick={() => run(step)}
                style={delay(80 + i * 30)}
                className={`flex w-full items-center gap-3 px-4 py-[7px] text-left transition-colors hover:bg-[var(--eh-surface-raised)] ${i ? "border-t border-[var(--eh-border-subtle)]" : ""} ${isNext ? "bg-[var(--eh-surface-raised)]" : ""}`}
              >
                <span
                  className={`flex h-[18px] w-[18px] shrink-0 items-center justify-center rounded-full border-[1.5px] ${isDone ? "border-[var(--eh-text)] bg-[var(--eh-text)] text-[var(--eh-bg)]" : "border-[var(--eh-border-heavy)]"}`}
                >
                  {isDone && <Icon name="check" className="h-3 w-3" />}
                </span>
                <span className="flex min-w-0 flex-1 flex-col">
                  <b
                    className={`text-list ${isDone ? "font-medium text-[var(--eh-text-faint)] line-through" : isNext ? "font-semibold text-[var(--eh-text)]" : "font-medium text-[var(--eh-text)]"}`}
                  >
                    {step.title}
                  </b>
                  <small className="text-caption text-[var(--eh-text-faint)]">{step.hint}</small>
                </span>
                {step.id === "apps" && !isDone && (
                  <span className="flex gap-1.5">
                    {APPS.slice(0, 3).map((a) => (
                      <img key={a.id} src={a.logo} alt="" className="h-[18px] w-[18px]" />
                    ))}
                  </span>
                )}
                {!isDone && (
                  <span className={`text-caption font-medium ${isNext ? "text-[var(--eh-text)]" : "text-[var(--eh-text-muted)]"}`}>
                    {isNext ? "Start ›" : "›"}
                  </span>
                )}
              </button>
            );
          })}
        </div>
      </Bubble>

      {open === "apps" && (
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
                Browse all apps in Connections
              </button>
              <button type="button" className={LINK} onClick={() => go({ kind: "connections" })}>
                Have two Gmail accounts? Add both
              </button>
            </span>
            <StepsPill done={done.size} total={total} />
          </Bubble>
        </>
      )}

      {open === "task" && (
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
                • <b className="text-[var(--eh-text)]">Needs you:</b> before I book or pay, I stop and ask. It shows up in Needs you and on
                your phone.
              </li>
              <li>
                • <b className="text-[var(--eh-text)]">Done:</b> you get the result here, with what I did.
              </li>
            </ul>
          </div>
          <StepsPill done={done.size} total={total} />
        </Bubble>
      )}

      <Dialog open={phoneOpen} onOpenChange={setPhoneOpen} size="sm" title="Connect your phone" data-testid="first-chat-phone-dialog">
        <div className="ob-mono flex flex-col items-center gap-3 py-2 text-center">
          <PhoneHandoffArt />
          <p className="text-caption text-[var(--eh-text-muted)]">Scan with the OpenSecond app to reach this computer from anywhere.</p>
          {pairing ? (
            <>
              <QrMatrixSvg value={qrValue} sizePx={168} label="Phone pairing QR" />
              <span data-testid="first-chat-pair-code" className="font-mono text-body font-semibold tracking-widest text-[var(--eh-text)]">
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
  );
}
