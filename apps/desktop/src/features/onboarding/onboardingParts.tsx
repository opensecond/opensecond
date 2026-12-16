import type { ReactNode } from "react";
import { Button, Icon, cn } from "@/design-system/index.ts";

export type StepDirection = "forward" | "back";
export type SetupStep = 1 | 2 | 3;

const STAGES = ["Welcome", "Think", "First chat"] as const;

/** The OpenSecond mark: a full disc and its crescent. */
export function OsMark({ size, className }: { size: number; className?: string }) {
  return (
    <svg viewBox="-54 -54 108 108" width={size} height={size} fill="currentColor" aria-hidden="true" className={className}>
      <circle cx="-14" r="35" />
      <path d="M14 -35A35 35 0 0 1 14 35A44.82187 44.82187 0 0 0 14 -35Z" />
    </svg>
  );
}

/** Canvas Stage Pill: one setup step, done (clickable), current or upcoming. */
export function StagePill({
  n,
  label,
  state,
  onSelect,
}: {
  n: number;
  label: string;
  state: "done" | "current" | "upcoming";
  onSelect?: () => void;
}) {
  const content = (
    <>
      <span
        className={cn(
          "grid h-5 w-5 place-items-center rounded-full text-micro font-semibold",
          state === "current" && "bg-[var(--eh-text)] text-[var(--eh-bg)]",
          state === "done" && "text-[var(--eh-text)] shadow-[inset_0_0_0_1px_var(--eh-border-heavy)]",
          state === "upcoming" && "bg-[var(--eh-surface-raised)] text-[var(--eh-text-faint)]",
        )}
      >
        {n}
      </span>
      {label}
    </>
  );
  const cls = cn(
    "inline-flex h-8 items-center gap-2 rounded-[var(--eh-radius-pill)] border pr-3.5 pl-1.5 text-list font-medium",
    state === "current"
      ? "border-[var(--eh-border-heavy)] bg-[var(--eh-card-bg)] text-[var(--eh-text)]"
      : "border-[var(--eh-border-subtle)] text-[var(--eh-text-faint)]",
    state === "done" && "text-[var(--eh-text-muted)]",
  );
  if (state === "done" && onSelect) {
    return (
      <button type="button" className={cn(cls, "cursor-pointer hover:text-[var(--eh-text)]")} onClick={onSelect}>
        {content}
      </button>
    );
  }
  return (
    <span className={cls} aria-current={state === "current" ? "step" : undefined}>
      {content}
    </span>
  );
}

export interface SetupShellProps {
  step: SetupStep;
  /** Which view is showing: a new view slides in, from the right going forward and from the left going back. */
  view: string;
  direction: StepDirection;
  /** The footer's left side; defaults to the privacy line. */
  note?: ReactNode;
  onBack?: () => void;
  /** Pressing a done stage pill (only Welcome can be done before the First chat). */
  onWelcome?: () => void;
  /** `center`: the content sits in the middle of the page (Welcome); `tight`: sub-pages under Think start higher. */
  align?: "top" | "tight" | "center";
  /** The header is the window's top bar: it drags the window and leaves room for the macOS traffic lights. */
  windowChrome?: boolean;
  children: ReactNode;
}

/** Canvas Setup Header, the page and its footer: privacy line on the left, Back on the right. */
export function SetupShell({
  step,
  view,
  direction,
  note,
  onBack,
  onWelcome,
  align = "top",
  windowChrome = false,
  children,
}: SetupShellProps) {
  return (
    <div
      data-testid="onboarding-flow"
      className="ob-mono flex min-h-0 flex-1 flex-col overflow-x-clip bg-[var(--eh-bg)] text-[var(--eh-text)]"
    >
      <header
        className={cn(
          "grid h-[72px] shrink-0 grid-cols-[1fr_auto_1fr] items-center border-b border-[var(--eh-border-subtle)] px-7",
          windowChrome && "eh-drag-region pl-[88px]",
        )}
      >
        <span className="flex items-center gap-2.5 text-list font-semibold">
          <OsMark size={22} />
          Set up OpenSecond
        </span>
        <nav data-testid="onboarding-stages" aria-label={`Step ${step} of 3`} className="eh-no-drag flex gap-2">
          {STAGES.map((label, i) => {
            const n = i + 1;
            return (
              <StagePill
                key={label}
                n={n}
                label={label}
                state={n < step ? "done" : n === step ? "current" : "upcoming"}
                onSelect={n === 1 ? onWelcome : undefined}
              />
            );
          })}
        </nav>
        <span className="justify-self-end text-caption text-[var(--eh-text-faint)]">About 2 minutes</span>
      </header>
      <main className="flex min-h-0 flex-1 flex-col overflow-y-auto">
        <div
          key={view}
          data-dir={direction}
          data-view={view}
          className={cn(
            "ob-step mx-auto flex w-full max-w-[1072px] flex-col px-8",
            align === "center" ? "my-auto py-10" : align === "tight" ? "pt-[30px] pb-10" : "pt-16 pb-10",
          )}
        >
          {children}
        </div>
      </main>
      <footer className="flex h-[76px] shrink-0 items-center justify-between gap-4 border-t border-[var(--eh-border-subtle)] px-7">
        <span className="flex items-center gap-2 text-caption text-[var(--eh-text-faint)]">
          {note ?? (
            <>
              <Icon name="lock" className="h-3.5 w-3.5" />
              Nothing leaves this computer until you choose
            </>
          )}
        </span>
        {onBack && (
          <Button size="lg" variant="secondary" data-testid="onboarding-back" onClick={onBack}>
            Back
          </Button>
        )}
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
