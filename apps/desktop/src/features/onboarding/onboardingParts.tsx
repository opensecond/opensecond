import type { CSSProperties, ReactNode } from "react";
import { Button, Icon, type IconName } from "@/design-system/index.ts";

/** Dotted drafting-paper ground behind the architectural diagrams (inline: no new utility classes). */
const DOTTED: CSSProperties = {
  backgroundImage: "radial-gradient(var(--eh-border-subtle) 1px, transparent 1px)",
  backgroundSize: "12px 12px",
};

function Node({ icon, title }: { icon: IconName; title: string }) {
  return (
    <span className="flex items-center gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface)] px-2.5 py-1.5">
      <Icon name={icon} className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
      <span className="text-caption font-semibold text-[var(--eh-text)]">{title}</span>
    </span>
  );
}

/** `[This computer] ──🔒──▶ [OpenSecond server]`: what connecting does, before any sign-in. Sized for a narrow column. */
export function ReconnectVisual() {
  return (
    <div
      data-testid="onboarding-reconnect-visual"
      className="flex w-full items-center justify-center rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] px-3 py-3.5"
      style={DOTTED}
    >
      <div className="flex items-center justify-center gap-1.5">
        <Node icon="laptop" title="This computer" />
        <span className="flex items-center gap-1 text-[var(--eh-text-faint)]" aria-hidden="true">
          <span className="w-3 border-t border-dashed border-current" />
          <Icon name="lock" className="h-3 w-3" />
          <span className="w-3 border-t border-dashed border-current" />
          <Icon name="arrow-right" className="h-3 w-3" />
        </span>
        <Node icon="server" title="OpenSecond server" />
      </div>
    </div>
  );
}

const BAR: CSSProperties = { height: 3, borderRadius: 2 };

export interface ObShellProps {
  step: 1 | 2;
  onBack?: () => void;
  children: ReactNode;
}

/** The calm onboarding frame: centred content, then the privacy line, the `— - -` step bars and Back. */
export function ObShell({ step, onBack, children }: ObShellProps) {
  return (
    <div data-testid="onboarding-flow" className="flex min-h-0 flex-1 flex-col bg-[var(--eh-bg)]">
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto px-6 py-8">
        <div className="m-auto flex w-full max-w-[680px] flex-col items-center gap-6">{children}</div>
      </div>
      <div className="flex items-center gap-4 border-t border-[var(--eh-border-subtle)] px-6 py-3">
        <span className="flex flex-1 items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
          <Icon name="lock" className="h-3.5 w-3.5" />
          Nothing leaves this computer until you choose
        </span>
        <span data-testid="onboarding-step-bars" aria-label={`Step ${step} of 3`} className="flex items-center gap-1.5">
          {[1, 2, 3].map((n) => (
            <span
              key={n}
              data-active={n === step || undefined}
              style={{ ...BAR, width: n === step ? 26 : 18, background: n === step ? "var(--eh-text)" : "var(--eh-border)" }}
            />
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
      <p className="text-list text-[var(--eh-text-muted)]">{text}</p>
    </div>
  );
}
