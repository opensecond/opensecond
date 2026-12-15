import type { ReactNode } from "react";
import { Button, Icon } from "@/design-system/index.ts";

export type StepDirection = "forward" | "back";

export interface ObShellProps {
  step: 1 | 2;
  /** Which view is showing: a new view slides in, from the right going forward and from the left going back. */
  view: string;
  direction: StepDirection;
  onBack?: () => void;
  children: ReactNode;
}

/** The calm onboarding frame: centred content, then the privacy line, the gliding step bars and Back. */
export function ObShell({ step, view, direction, onBack, children }: ObShellProps) {
  return (
    <div data-testid="onboarding-flow" className="ob-mono flex min-h-0 flex-1 flex-col overflow-x-clip bg-[var(--eh-bg)]">
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto px-6 py-8">
        <div
          key={view}
          data-dir={direction}
          data-view={view}
          className="ob-step m-auto flex w-full max-w-[680px] flex-col items-center gap-6"
        >
          {children}
        </div>
      </div>
      <div className="flex items-center gap-4 border-t border-[var(--eh-border-subtle)] px-6 py-3">
        <span className="flex flex-1 items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
          <Icon name="lock" className="h-3.5 w-3.5" />
          Nothing leaves this computer until you choose
        </span>
        <span data-testid="onboarding-step-bars" aria-label={`Step ${step} of 3`} className="flex items-center gap-1.5">
          {[1, 2, 3].map((n) => (
            <span key={n} className="ob-bar" data-active={n === step || undefined} />
          ))}
        </span>
        <span className="flex flex-1 justify-end">
          {onBack && (
            <Button
              size="sm"
              variant="ghost"
              data-testid="onboarding-back"
              iconLeft={<Icon name="arrow-left" className="h-3.5 w-3.5" />}
              onClick={onBack}
            >
              Back
            </Button>
          )}
        </span>
      </div>
    </div>
  );
}

/** The centred title block every onboarding screen opens with. */
export function ObTitle({ eyebrow, title, text }: { eyebrow?: ReactNode; title: string; text: string }) {
  return (
    <div className="flex flex-col items-center gap-1.5 text-center">
      {eyebrow && (
        <span className="flex items-center gap-1.5 text-micro font-semibold uppercase tracking-wide text-[var(--eh-text-faint)]">
          {eyebrow}
        </span>
      )}
      <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">{title}</h1>
      <p className="text-list text-balance text-[var(--eh-text-muted)]">{text}</p>
    </div>
  );
}
