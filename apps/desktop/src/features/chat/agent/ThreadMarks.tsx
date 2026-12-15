import { useId, useState, type ReactNode } from "react";
import { Icon, cn, type IconName } from "@/design-system/index.ts";

const DOTS = [6, 12, 18].flatMap((y, row) => [6, 12, 18].map((x, col) => ({ x, y, delay: (row + col) * 0.16 })));

/** The quiet dotted live mark: still when idle, a slow diagonal opacity wave while working. */
export function LiveMark({ working, size = 20, className }: { working: boolean; size?: number; className?: string }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      data-working={working ? "true" : "false"}
      className={cn("eh-live-mark shrink-0", className)}
    >
      {DOTS.map((d) => (
        <circle key={`${d.x}-${d.y}`} cx={d.x} cy={d.y} r={1.7} style={working ? { animationDelay: `${d.delay}s` } : undefined} />
      ))}
    </svg>
  );
}

/**
 * One shimmering phase word beside the live mark. There is deliberately no timer. `lead` (an Agent's emblem and name)
 * takes the live mark's place, so a row says whose phase it is: `Research Analyst · Reading files`.
 */
export function PhaseWord({
  label,
  className,
  testId = "phase-word",
  lead,
}: {
  label: string;
  className?: string;
  testId?: string;
  lead?: ReactNode;
}) {
  return (
    <div data-testid={testId} role="status" aria-live="polite" className={cn("inline-flex min-w-0 items-center gap-[8px]", className)}>
      {lead ?? <LiveMark working />}
      <span data-slot="phase" className="eh-phase-shimmer min-w-0 truncate text-chat">
        {label}
      </span>
    </div>
  );
}

/** "Worked for 1m 4s ▾": a recap, not a log. The steps stay folded until asked for. */
export function WorkedRecap({
  label,
  children,
  defaultOpen = false,
  lead,
}: {
  label: string;
  children: ReactNode;
  defaultOpen?: boolean;
  /** A turn header (mark, author, time) the folded recap sits inline beside, as a quiet caption. */
  lead?: ReactNode;
}) {
  const [open, setOpen] = useState(defaultOpen);
  const panelId = useId();
  const toggle = (
    <button
      type="button"
      aria-expanded={open}
      aria-controls={panelId}
      onClick={() => setOpen((v) => !v)}
      className={cn(
        "inline-flex items-center self-start rounded-[var(--eh-radius-sm)] transition-colors duration-150 hover:text-[var(--eh-text-primary)]",
        lead ? "gap-1 text-caption text-[var(--eh-text-tertiary)]" : "gap-1.5 text-chat text-[var(--eh-text-secondary)]",
      )}
    >
      <span>{label}</span>
      <Icon
        name="chevron-down"
        className={cn(lead ? "h-3 w-3" : "h-[16px] w-[16px]", "transition-transform duration-200", open && "rotate-180")}
      />
    </button>
  );
  return (
    <div data-testid="worked-recap" className="flex flex-col">
      {lead ? (
        <div className="flex min-w-0 items-center gap-2">
          {lead}
          <span aria-hidden="true" className="text-micro text-[var(--eh-text-tertiary)]">
            ·
          </span>
          {toggle}
        </div>
      ) : (
        toggle
      )}
      {open && (
        <div
          id={panelId}
          data-testid="worked-recap-steps"
          className="mt-[8px] mb-[4px] ml-[7px] flex flex-col gap-[8px] border-l border-[var(--eh-border-default)] py-0.5 pl-[18px] text-body text-[var(--eh-text-tertiary)]"
        >
          {children}
        </div>
      )}
    </div>
  );
}

/** One recap line: a 14px tertiary glyph and a sentence. */
export function RecapLine({ icon, children }: { icon: IconName; children: ReactNode }) {
  return (
    <div className="flex items-center gap-2">
      <Icon name={icon} className="h-[14px] w-[14px] text-[var(--eh-text-tertiary)]" />
      <span className="min-w-0 truncate">{children}</span>
    </div>
  );
}

export interface HelperChipProps {
  name: string;
  hue: number;
  glyph: IconName;
  status: string;
  className?: string;
}

/** A helper (sub-agent): a 28px pill with its hue disc and glyph, then a plain status word. */
export function HelperChip({ name, hue, glyph, status, className }: HelperChipProps) {
  return (
    <span data-testid="helper-chip" className={cn("eh-chip-in inline-flex items-center gap-2", className)}>
      <span className="inline-flex h-[28px] max-w-[192px] items-center gap-[6px] rounded-full border border-[var(--eh-border-light)] bg-[var(--eh-surface-l3)] pr-[8px] pl-[6px] text-body whitespace-nowrap text-[var(--eh-text-secondary)]">
        <span
          aria-hidden="true"
          data-hue={hue}
          style={{ backgroundColor: `var(--eh-agent-hue-${hue})` }}
          className="inline-grid h-[16px] w-[16px] shrink-0 place-items-center rounded-full text-[var(--eh-brand-fg)]"
        >
          <Icon name={glyph} weight="fill" className="h-[10px] w-[10px]" />
        </span>
        <span className="truncate">{name}</span>
      </span>
      <span className="text-body text-[var(--eh-text-tertiary)]">{status}</span>
    </span>
  );
}
