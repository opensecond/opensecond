import type { ReactNode } from "react";
import { CAST_WASH, CastTile, Icon, LogoTile, OsMark, cn, useTheme } from "@/design-system/index.ts";
import { markForConnector } from "@/features/connections/connectorMarks.ts";
import { LocalOnlyBadge } from "@/features/privacy/LocalOnly.tsx";
import { useAgentsRuntime, type AgentsStarterTeammate } from "@/plugins/agents/agentsRouteIds.ts";
import { Accent, StepDots, SunButton } from "./onboardingParts.tsx";
import { CloudVignette, CottageVignette, VillageScene, useSceneMode } from "./WarmScene.tsx";

/** The Morning / Evening pill: flips the whole app between its two looks. */
export function MorningEveningToggle({ className }: { className?: string }) {
  const { scheme, setAppearance } = useTheme();
  const evening = scheme === "dark";
  const item = (on: boolean) =>
    cn(
      "inline-flex h-9 items-center gap-2 rounded-[var(--eh-radius-pill)] px-4 text-list font-medium transition-colors",
      on ? "bg-[var(--eh-sun)] text-[var(--eh-sun-ink)]" : "text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
    );
  return (
    <div
      role="radiogroup"
      aria-label="Look"
      data-testid="onboarding-look-toggle"
      className={cn(
        "eh-no-drag inline-flex gap-1 rounded-[var(--eh-radius-pill)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-1 shadow-[var(--eh-shadow-xs)]",
        className,
      )}
    >
      <button type="button" role="radio" aria-checked={!evening} className={item(!evening)} onClick={() => setAppearance("light")}>
        <Icon name="sun" className="h-4 w-4" />
        Morning
      </button>
      <button type="button" role="radio" aria-checked={evening} className={item(evening)} onClick={() => setAppearance("dark")}>
        <Icon name="moon" className="h-4 w-4" />
        Evening
      </button>
    </div>
  );
}

// ── OB1 / OB2 · Welcome ─────────────────────────────────────────────────────────────────────────────────────────

export interface WelcomeStepProps {
  windowChrome: boolean;
  onGetStarted: () => void;
  onSignIn: () => void;
}

/** Split welcome: the greeting and one golden button on the left, the village on the right with the Lead peeking. */
export function WelcomeStep({ windowChrome, onGetStarted, onSignIn }: WelcomeStepProps) {
  const mode = useSceneMode();
  const agentsRuntime = useAgentsRuntime();
  const greeting = mode === "evening" ? "Good evening." : "Good morning.";
  return (
    <div
      data-testid="onboarding-flow"
      className="ob-mono ob-warm grid min-h-0 flex-1 grid-cols-1 bg-[var(--eh-bg)] text-[var(--eh-text)] md:grid-cols-[minmax(420px,44%)_1fr]"
    >
      <section
        data-testid="onboarding-step-welcome"
        className={cn("relative flex min-h-0 flex-col px-14 pt-8 pb-10", windowChrome && "eh-drag-region pt-12")}
      >
        <StepDots step={1} className="eh-no-drag self-end" />
        <div className="my-auto max-w-[520px] py-10">
          <p className="mb-9 flex items-center gap-3 text-body-lg font-semibold">
            <OsMark size={26} />
            OpenSecond
            <span className="h-5 w-px bg-[var(--eh-border-heavy)]" aria-hidden="true" />
            <span className="font-normal text-[var(--eh-text-muted)]">by Calico</span>
          </p>
          <h1 className="text-display leading-[1.02] font-semibold tracking-[-0.04em]">
            {greeting}
            <br />
            Let’s get you <Accent>settled in.</Accent>
          </h1>
          <p className="mt-7 max-w-[460px] text-lead text-[var(--eh-text-muted)]">
            OpenSecond lives on your computer. Your chats, memory, and keys stay right here with you.
          </p>
          <div className="eh-no-drag mt-10 flex flex-wrap items-center gap-5">
            <SunButton testId="onboarding-get-started" onClick={onGetStarted}>
              Get started
            </SunButton>
            <span className="text-list text-[var(--eh-text-muted)]">Takes about 2 minutes</span>
          </div>
        </div>
        <p className="eh-no-drag text-list text-[var(--eh-text-muted)]">
          Already on another computer?{" "}
          <button
            type="button"
            data-testid="onboarding-connect-link"
            className="text-[var(--eh-text)] underline decoration-[var(--eh-border-heavy)] underline-offset-[3px] hover:decoration-[var(--eh-text)]"
            onClick={onSignIn}
          >
            Sign in
          </button>
        </p>
      </section>
      <section aria-hidden="false" className="relative hidden min-h-0 overflow-hidden md:block" data-testid="onboarding-welcome-scene">
        <VillageScene mode={mode} />
        <MorningEveningToggle className="absolute top-6 right-6" />
        <div className="ob-peek pointer-events-none absolute bottom-[-30px] left-[30%]">
          {agentsRuntime ? (
            <agentsRuntime.TeammateAvatar role="lead" state="idle" size={240} decorative />
          ) : (
            <CastTile role="lead" size={120} radius={60} decorative />
          )}
        </div>
      </section>
    </div>
  );
}

// ── OB3 · Where should OpenSecond live? ─────────────────────────────────────────────────────────────────────────

export type HomeChoice = "local" | "cloud";

function ChoiceCard({
  selected,
  onSelect,
  art,
  title,
  badge,
  line,
  testId,
}: {
  selected: boolean;
  onSelect: () => void;
  art: ReactNode;
  title: string;
  badge?: string;
  line: string;
  testId: string;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      data-testid={testId}
      onClick={onSelect}
      className={cn(
        "group flex flex-col overflow-hidden rounded-[28px] border-2 bg-[var(--eh-card-bg)] text-left transition-[border-color,box-shadow] duration-200",
        selected
          ? "border-[var(--eh-sun)] shadow-[0_18px_40px_-24px_var(--eh-sun)]"
          : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
      )}
    >
      <div className="relative aspect-[600/360] w-full overflow-hidden">{art}</div>
      <div className="flex items-start gap-4 px-7 pt-6 pb-7">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-3">
            <span className="text-title font-semibold tracking-[-0.02em]">{title}</span>
            {badge ? (
              <span className="rounded-[var(--eh-radius-pill)] bg-[var(--eh-sun-soft)] px-3 py-1 text-caption font-semibold text-[var(--eh-sun-text)]">
                {badge}
              </span>
            ) : null}
          </div>
          <p className="mt-2 text-body-lg text-[var(--eh-text-muted)]">{line}</p>
        </div>
        <span
          aria-hidden="true"
          className={cn(
            "mt-1 grid h-7 w-7 shrink-0 place-items-center rounded-full border-2",
            selected ? "border-[var(--eh-sun)] bg-[var(--eh-sun)] text-[var(--eh-sun-ink)]" : "border-[var(--eh-border-heavy)]",
          )}
        >
          {selected ? <Icon name="check" className="h-4 w-4" /> : null}
        </span>
      </div>
    </button>
  );
}

export function HomeStep({ choice, onChoose }: { choice: HomeChoice; onChoose: (c: HomeChoice) => void }) {
  const mode = useSceneMode();
  const agentsRuntime = useAgentsRuntime();
  return (
    <div data-testid="onboarding-step-home" className="flex flex-col items-center text-center">
      <h1 className="text-hero font-semibold tracking-[-0.035em]">
        Where should OpenSecond <Accent>live?</Accent>
      </h1>
      <p className="mt-3 text-body-lg text-[var(--eh-text-muted)]">Pick where your chats, memory, and teammates stay.</p>
      <div role="radiogroup" aria-label="Where OpenSecond lives" className="mt-9 grid w-full gap-6 md:grid-cols-2">
        <ChoiceCard
          testId="onboarding-home-local"
          selected={choice === "local"}
          onSelect={() => onChoose("local")}
          title="On this computer"
          badge="Recommended"
          line="Free · runs privately on your Mac or PC · works offline"
          art={
            <>
              <CottageVignette mode={mode} />
              <div className="absolute top-[56%] left-[51%]">
                {agentsRuntime ? (
                  <agentsRuntime.TeammateAvatar role="lead" state="idle" size={50} decorative />
                ) : (
                  <CastTile role="lead" size={40} radius={20} decorative />
                )}
              </div>
            </>
          }
        />
        <ChoiceCard
          testId="onboarding-home-cloud"
          selected={choice === "cloud"}
          onSelect={() => onChoose("cloud")}
          title="OpenSecond Cloud"
          line="Always-on private server · ready in 30 seconds"
          art={<CloudVignette mode={mode} />}
        />
      </div>
      <p className="mt-7 text-body-lg text-[var(--eh-text-muted)]">You can move between them anytime — your memory comes with you.</p>
    </div>
  );
}

// ── OB5 · Pick your first teammates ─────────────────────────────────────────────────────────────────────────────

export function TeammatesStep({
  starters,
  picks,
  onToggle,
}: {
  starters: readonly AgentsStarterTeammate[];
  picks: readonly string[];
  onToggle: (id: string) => void;
}) {
  const mode = useSceneMode();
  const agentsRuntime = useAgentsRuntime();
  const count = picks.length;
  const words = ["none", "one", "two", "three", "four"];
  return (
    <div data-testid="onboarding-step-teammates" className="flex flex-col items-center text-center">
      <h1 className="text-hero font-semibold tracking-[-0.035em]">
        Who should take things off your plate <Accent>first?</Accent>
      </h1>
      <p className="mt-3 text-body-lg text-[var(--eh-text-muted)]">
        {count > 0 ? `We picked ${words[count] ?? count} to start.` : "Pick one or more to start."} Tap to add or remove, now or any day.
      </p>
      <div className="mt-9 grid w-full gap-5 sm:grid-cols-2 xl:grid-cols-4">
        {starters.map((t) => {
          const on = picks.includes(t.id);
          return (
            <button
              key={t.id}
              type="button"
              role="checkbox"
              aria-checked={on}
              data-testid={`onboarding-teammate-${t.id}`}
              onClick={() => onToggle(t.id)}
              className={cn(
                "flex flex-col overflow-hidden rounded-[24px] border-2 bg-[var(--eh-card-bg)] text-left transition-[border-color,box-shadow] duration-200",
                on
                  ? "border-[var(--eh-sun)] shadow-[0_18px_40px_-26px_var(--eh-sun)]"
                  : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
              )}
            >
              <div
                className="relative flex h-[256px] flex-col items-center justify-end px-4 pb-4"
                style={{ background: CAST_WASH[mode][t.role] }}
              >
                <span
                  aria-hidden="true"
                  className={cn(
                    "absolute top-4 right-4 grid h-7 w-7 place-items-center rounded-full border-2",
                    on
                      ? "border-[var(--eh-sun)] bg-[var(--eh-sun)] text-[var(--eh-sun-ink)]"
                      : "border-[var(--eh-border-heavy)] bg-[var(--eh-card-bg)]",
                  )}
                >
                  {on ? <Icon name="check" className="h-4 w-4" /> : null}
                </span>
                {agentsRuntime ? (
                  <agentsRuntime.TeammateAvatar role={t.role} state={on ? "happy" : "idle"} size={150} decorative className="mb-[-6px]" />
                ) : (
                  <CastTile role={t.role} size={72} radius={36} decorative className="mb-4" />
                )}
                <span className="relative w-full rounded-[16px] bg-[var(--eh-card-bg)] px-4 py-3 shadow-[var(--eh-shadow-xs)]">
                  <span className="block text-list font-semibold text-[var(--eh-text)]">{t.moment.title}</span>
                  <span className="block text-caption text-[var(--eh-text-muted)]">{t.moment.when}</span>
                </span>
              </div>
              <div className="flex flex-1 flex-col gap-2 px-5 pt-5 pb-6">
                <span className="text-card-title font-semibold tracking-[-0.015em]">{t.name}</span>
                <span className="text-list leading-relaxed text-[var(--eh-text-muted)]">{t.job}</span>
              </div>
            </button>
          );
        })}
      </div>
    </div>
  );
}

// ── OB6 · Plug in your first apps (private by default) ──────────────────────────────────────────────────────────

export interface StarterApp {
  /** The connector id (`gmail`, `google-calendar`, `slack`, `github`). */
  id: string;
  name: string;
  line: string;
}

export const STARTER_APPS: readonly StarterApp[] = [
  { id: "gmail", name: "Gmail", line: "Drafts replies and spots what needs you" },
  { id: "google-calendar", name: "Google Calendar", line: "Renewals, travel, and your week" },
  { id: "slack", name: "Slack", line: "Catches what's asked of you" },
  { id: "github", name: "GitHub", line: "Pull requests, checks, and releases" },
];

export type AppConnectState = "idle" | "connecting" | "connected" | "later";

export interface AppsStepProps {
  states: Readonly<Record<string, AppConnectState>>;
  onConnect: (app: StarterApp) => void;
  /** Personal messages stay on this computer. */
  personalLocal: boolean;
  onPersonalLocal: (on: boolean) => void;
  /** Why the privacy switch can't save, if it can't. */
  privacyNote?: string | null;
}

export function AppsStep({ states, onConnect, personalLocal, onPersonalLocal, privacyNote }: AppsStepProps) {
  const agentsRuntime = useAgentsRuntime();
  return (
    <div data-testid="onboarding-step-apps" className="mx-auto flex w-full max-w-[760px] flex-col items-center text-center">
      <h1 className="text-hero font-semibold tracking-[-0.035em]">
        Let them see only <Accent>what you pick.</Accent>
      </h1>
      <p className="mt-3 text-body-lg text-[var(--eh-text-muted)]">
        Connect a few now or later. Each app asks before your teammates use it.
      </p>
      <ul className="mt-8 w-full divide-y divide-[var(--eh-border-subtle)] overflow-hidden rounded-[24px] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] text-left">
        {STARTER_APPS.map((app) => {
          const state = states[app.id] ?? "idle";
          const mark = markForConnector(app.id);
          return (
            <li key={app.id} data-testid={`onboarding-app-${app.id}`} className="flex items-center gap-4 px-6 py-4">
              <LogoTile src={mark.logo} mono={mark.mono} size="sm">
                <Icon name={mark.icon ?? "plug"} className="h-5 w-5" />
              </LogoTile>
              <span className="min-w-0 flex-1">
                <span className="block text-body-lg font-semibold">{app.name}</span>
                <span className="block text-list text-[var(--eh-text-muted)]">{app.line}</span>
              </span>
              {state === "connected" ? (
                <span className="inline-flex items-center gap-1.5 text-list font-medium text-[var(--eh-success-text)]">
                  <Icon name="check" className="h-4 w-4" />
                  Connected
                </span>
              ) : state === "later" ? (
                <span className="text-list text-[var(--eh-text-muted)]">Add it later in Apps</span>
              ) : (
                <button
                  type="button"
                  data-testid={`onboarding-app-connect-${app.id}`}
                  disabled={state === "connecting"}
                  onClick={() => onConnect(app)}
                  className="inline-flex h-10 items-center gap-2 rounded-[var(--eh-radius-pill)] border border-[var(--eh-border-heavy)] px-5 text-list font-semibold hover:bg-[var(--eh-surface-raised)] disabled:opacity-60"
                >
                  {state === "connecting" ? <Icon name="loader" className="h-4 w-4 animate-spin" /> : null}
                  Connect
                </button>
              )}
            </li>
          );
        })}
        <li data-testid="onboarding-app-personal" className="flex items-center gap-4 bg-[var(--eh-surface-raised)] px-6 py-5">
          <span className="grid h-12 w-12 shrink-0 place-items-center">
            {agentsRuntime ? (
              <agentsRuntime.TeammateAvatar role="guard" state="idle" size={48} decorative />
            ) : (
              <CastTile role="guard" size={40} radius={20} decorative />
            )}
          </span>
          <span className="min-w-0 flex-1">
            <span className="flex flex-wrap items-center gap-2">
              <span className="text-body-lg font-semibold">Personal messages</span>
              <span className="text-list text-[var(--eh-text-muted)]">WhatsApp / iMessage</span>
              {personalLocal ? <LocalOnlyBadge /> : null}
            </span>
            <span className="block text-list text-[var(--eh-text-muted)]">
              {personalLocal
                ? "Local only · stays on your computer. Private chats never leave your machine or touch cloud AI."
                : "Your teammates may use them with any AI you've connected."}
            </span>
            {privacyNote ? <span className="mt-1 block text-caption text-[var(--eh-text-muted)]">{privacyNote}</span> : null}
          </span>
          <button
            type="button"
            role="switch"
            aria-checked={personalLocal}
            aria-label="Keep personal messages on this computer"
            data-testid="onboarding-personal-local"
            onClick={() => onPersonalLocal(!personalLocal)}
            className={cn(
              "relative inline-flex h-7 w-12 shrink-0 items-center rounded-full transition-colors",
              personalLocal ? "bg-[var(--eh-success)]" : "bg-[var(--eh-control-off)]",
            )}
          >
            <span
              aria-hidden="true"
              className={cn(
                "block h-5 w-5 rounded-full bg-[var(--eh-switch-thumb)] transition-transform",
                personalLocal ? "translate-x-[24px]" : "translate-x-[4px]",
              )}
            />
          </button>
        </li>
      </ul>
    </div>
  );
}
