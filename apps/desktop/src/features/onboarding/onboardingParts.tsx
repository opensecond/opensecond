import type { ReactNode } from "react";
import { Button, Icon, OsMark, cn } from "@/design-system/index.ts";

export type StepDirection = "forward" | "back";
/** Welcome, Where it lives, Your AI, First teammates, First apps. */
export type SetupStep = 1 | 2 | 3 | 4 | 5;

const STEPS = ["Welcome", "Where it lives", "Your AI", "Teammates", "Apps"] as const;
export const SETUP_STEP_COUNT = STEPS.length;

/** How long setup has left, said the way a person would. */
export function timeLeft(step: SetupStep): string {
  return step <= 2 ? "About 2 minutes left" : step === 3 ? "About a minute left" : "Under a minute left";
}

/** The progress dots: the current step is a short sun pill, the ones done are ink, the rest quiet. */
export function StepDots({ step, className }: { step: SetupStep; className?: string }) {
  return (
    <nav
      data-testid="onboarding-stages"
      aria-label={`Step ${step} of ${SETUP_STEP_COUNT}`}
      className={cn("flex items-center gap-1.5", className)}
    >
      {STEPS.map((label, i) => {
        const n = i + 1;
        const state = n < step ? "done" : n === step ? "current" : "upcoming";
        return (
          <span
            key={label}
            title={label}
            aria-current={state === "current" ? "step" : undefined}
            className={cn(
              "h-1.5 rounded-full transition-[width,background-color] duration-300",
              state === "current" ? "w-6 bg-[var(--eh-sun)]" : "w-1.5",
              state === "done" && "bg-[var(--eh-text-muted)]",
              state === "upcoming" && "bg-[var(--eh-border-heavy)]",
            )}
          />
        );
      })}
    </nav>
  );
}

/** The warm primary pill: "Get started", "Continue". The sun means go. */
export function SunButton({
  children,
  onClick,
  disabled,
  loading,
  testId,
  className,
}: {
  children: ReactNode;
  onClick: () => void;
  disabled?: boolean;
  loading?: boolean;
  testId?: string;
  className?: string;
}) {
  return (
    <button
      type="button"
      data-testid={testId}
      disabled={disabled || loading}
      aria-busy={loading || undefined}
      onClick={onClick}
      className={cn(
        "ob-sun inline-flex h-12 items-center justify-center gap-2.5 rounded-[var(--eh-radius-pill)] bg-[var(--eh-sun)] px-6 text-body-lg font-semibold text-[var(--eh-sun-ink)]",
        "transition-[background-color,transform] duration-150 hover:bg-[var(--eh-sun-hover)] active:scale-[0.98]",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        "disabled:cursor-not-allowed disabled:opacity-60",
        className,
      )}
    >
      {loading ? <Icon name="loader" className="h-4 w-4 animate-spin" /> : null}
      {children}
      {loading ? null : <Icon name="arrow-right" className="ob-arrow h-4 w-4" />}
    </button>
  );
}

/** One italic serif word in a headline, the warm accent ("settled in", "live?"). */
export function Accent({ children }: { children: ReactNode }) {
  return <span className="eh-serif-accent">{children}</span>;
}

export interface SetupShellProps {
  step: SetupStep;
  /** Which view is showing: a new view slides in, from the right going forward and from the left going back. */
  view: string;
  direction: StepDirection;
  /** The footer's middle line; defaults to the privacy line. */
  note?: ReactNode;
  onBack?: () => void;
  /** Kept for the Connect pages: going back to the very start. */
  onWelcome?: () => void;
  /** The footer's Continue pill, when the step has one. */
  onContinue?: () => void;
  continueLabel?: string;
  continueDisabled?: boolean;
  continueLoading?: boolean;
  /** `center`: the content sits in the middle of the page; `tight`: sub-pages under Your AI start higher. */
  align?: "top" | "tight" | "center";
  /** The header is the window's top bar: it drags the window and leaves room for the macOS traffic lights. */
  windowChrome?: boolean;
  children: ReactNode;
}

/** The setup frame: mark and name, progress dots, time left; the page; Back, a quiet line, and Continue. */
export function SetupShell({
  step,
  view,
  direction,
  note,
  onBack,
  onContinue,
  continueLabel = "Continue",
  continueDisabled,
  continueLoading,
  align = "top",
  windowChrome = false,
  children,
}: SetupShellProps) {
  return (
    <div
      data-testid="onboarding-flow"
      className="ob-mono ob-warm flex min-h-0 flex-1 flex-col overflow-x-clip bg-[var(--eh-bg)] text-[var(--eh-text)]"
    >
      <header
        className={cn("grid h-[64px] shrink-0 grid-cols-[1fr_auto_1fr] items-center px-7", windowChrome && "eh-drag-region pl-[88px]")}
      >
        <span className="flex items-center gap-2.5 text-body-lg font-semibold">
          <OsMark size={22} />
          OpenSecond
        </span>
        <StepDots step={step} className="eh-no-drag" />
        <span className="justify-self-end text-caption text-[var(--eh-text-muted)]">{timeLeft(step)}</span>
      </header>
      <main className="flex min-h-0 flex-1 flex-col overflow-y-auto">
        <div
          key={view}
          data-dir={direction}
          data-view={view}
          className={cn(
            "ob-step mx-auto flex w-full max-w-[1120px] flex-col px-8",
            align === "center" ? "my-auto py-10" : align === "tight" ? "pt-[30px] pb-10" : "pt-12 pb-10",
          )}
        >
          {children}
        </div>
      </main>
      <footer className="grid h-[80px] shrink-0 grid-cols-[1fr_auto_1fr] items-center gap-4 border-t border-[var(--eh-border-subtle)] px-7">
        <span>
          {onBack && (
            <Button
              size="lg"
              variant="secondary"
              data-testid="onboarding-back"
              className="rounded-[var(--eh-radius-pill)] px-6"
              onClick={onBack}
            >
              Back
            </Button>
          )}
        </span>
        <span className="flex items-center justify-center gap-2 text-center text-caption text-[var(--eh-text-muted)]">
          {note ?? (
            <>
              <Icon name="lock" className="h-3.5 w-3.5" />
              Nothing leaves this computer until you choose
            </>
          )}
        </span>
        <span className="justify-self-end">
          {onContinue && (
            <SunButton testId="onboarding-continue" onClick={onContinue} disabled={continueDisabled} loading={continueLoading}>
              {continueLabel}
            </SunButton>
          )}
        </span>
      </footer>
    </div>
  );
}

/** "Step 2 · Think": the small caps line above a title. */
export function Eyebrow({ children }: { children: ReactNode }) {
  return <p className="mb-3 text-caption font-semibold tracking-[0.08em] text-[var(--eh-text-faint)] uppercase">{children}</p>;
}

/** The quiet "‹ Back to …" line above a sub-page title. */
export function BackLine({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      data-testid="onboarding-back-line"
      onClick={onClick}
      className="mb-3 self-start text-caption text-[var(--eh-text-faint)] hover:text-[var(--eh-text)]"
    >
      ‹ {children}
    </button>
  );
}

/** A sub-page title (Use another AI and the pages under it). */
export function SubTitle({ title, text }: { title: string; text: string }) {
  return (
    <>
      <h1 className="text-title font-semibold tracking-[-0.03em]">{title}</h1>
      <p className="mt-2 text-body-lg text-[var(--eh-text-faint)]">{text}</p>
    </>
  );
}

export interface PlanCardProps {
  logo: ReactNode;
  name: string;
  plans: string;
  note: ReactNode;
  /** `detected`: found on this computer and signed in, outlined in the ink. */
  detected?: boolean;
  /** The top-right hint: "Found, signed in", or a checking line. */
  hint?: ReactNode;
  action: ReactNode;
  testId?: string;
}

/** Canvas Plan Card: an AI plan the person may already pay for. */
export function PlanCard({ logo, name, plans, note, detected, hint, action, testId }: PlanCardProps) {
  return (
    <div
      data-testid={testId}
      data-state={detected ? "detected" : "idle"}
      className={cn(
        "flex h-full flex-col gap-1 rounded-[var(--eh-radius-lg)] border bg-[var(--eh-card-bg)] p-6 transition-[border-color] duration-200",
        detected
          ? "border-[var(--eh-text)] shadow-[inset_0_0_0_0.5px_var(--eh-text)]"
          : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
      )}
    >
      <div className="mb-[18px] flex items-center justify-between">
        {logo}
        {hint && <span className="flex items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">{hint}</span>}
      </div>
      <div className="text-card-title font-semibold tracking-[-0.02em]">{name}</div>
      <div className="text-list text-[var(--eh-text-muted)]">{plans}</div>
      <div className="mt-2.5 text-list leading-normal text-[var(--eh-text-faint)]">{note}</div>
      <div className="mt-auto flex pt-5 [&>*]:flex-1">{action}</div>
    </div>
  );
}
