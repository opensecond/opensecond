import { Icon, QUIET_PALETTES, cn, type QuietThemeOption } from "@/design-system/index.ts";

export interface QuietThemeTileProps {
  option: QuietThemeOption;
  active: boolean;
  onSelect: () => void;
  testId?: string;
  className?: string;
}

/** One of the four themes: a miniature window drawn in the theme's own ladder and ink. */
export function QuietThemeTile({ option, active, onSelect, testId, className }: QuietThemeTileProps) {
  const p = QUIET_PALETTES[option.id];
  const glass = option.id === "liquid-glass";
  return (
    <button
      type="button"
      data-testid={testId ?? `theme-option-${option.id}`}
      aria-pressed={active}
      onClick={onSelect}
      className={cn(
        "group flex flex-col gap-2 rounded-[var(--eh-radius-card)] border p-2 text-left transition-colors",
        className,
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        active
          ? "border-[var(--eh-selected-border)] bg-[var(--eh-selected-bg)]"
          : "border-[var(--eh-border-default)] hover:bg-[var(--eh-nav-hover)]",
      )}
    >
      <div
        aria-hidden="true"
        className={cn("relative flex h-[76px] overflow-hidden rounded-[var(--eh-radius-field)]", glass && "eh-theme-tile-glass")}
        style={{ background: glass ? undefined : p.desktopChrome, border: `1px solid ${p.borderDefault}` }}
      >
        <div className="flex w-[30%] flex-col gap-1 p-1.5" style={{ background: p.desktopSidebar }}>
          <div className="h-1.5 w-3/4 rounded-full" style={{ background: p.textTertiary, opacity: 0.5 }} />
          <div className="h-2.5 rounded-[4px]" style={{ background: p.brandAccentBg }} />
          <div className="h-1.5 w-2/3 rounded-full" style={{ background: p.textTertiary, opacity: 0.35 }} />
        </div>
        <div
          className="m-1 ml-0 flex flex-1 flex-col justify-between rounded-[var(--eh-radius-sm)] p-1.5"
          style={{ background: p.desktopContent }}
        >
          <div className="ml-auto h-2.5 w-1/2 rounded-full" style={{ background: p.surfaceL3 }} />
          <div className="h-1.5 w-3/4 rounded-full" style={{ background: p.textSecondary, opacity: 0.6 }} />
          <div
            className="flex items-center justify-between rounded-full px-1 py-0.5"
            style={{ background: p.surfaceL2, border: `1px solid ${p.borderDefault}` }}
          >
            <div className="h-1 w-1/3 rounded-full" style={{ background: p.textTertiary, opacity: 0.5 }} />
            <div className="h-2.5 w-2.5 rounded-full" style={{ background: p.brand }} />
          </div>
        </div>
      </div>
      <div className="flex items-center justify-between gap-2 px-0.5">
        <div className="min-w-0">
          <div className="truncate text-list font-semibold text-[var(--eh-text)]">{option.name}</div>
          <div className="truncate text-micro text-[var(--eh-text-muted)]">{option.tagline}</div>
        </div>
        {active && <Icon name="check" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />}
      </div>
    </button>
  );
}
