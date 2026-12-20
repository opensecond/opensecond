import { APPEARANCE_LABELS, Icon, PALETTES, cn, type Appearance, type Palette } from "@/design-system/index.ts";

/** The three appearance choices: Morning (light), Evening (dark), or follow the sun (the system setting). */
export const THEME_OPTIONS: readonly { appearance: Appearance; name: string }[] = [
  { appearance: "light", name: APPEARANCE_LABELS.light },
  { appearance: "dark", name: APPEARANCE_LABELS.dark },
  { appearance: "system", name: APPEARANCE_LABELS.system },
];

export interface ThemeTileProps {
  appearance: Appearance;
  name: string;
  active: boolean;
  onSelect: () => void;
  testId?: string;
  className?: string;
}

function Window({ p }: { p: Palette }) {
  return (
    <div className="flex h-full flex-1" style={{ background: p.desktopSidebar }}>
      <div className="w-[30%]" />
      <div className="flex flex-1 flex-col gap-1 p-2" style={{ background: p.bgPrimary }}>
        <div className="h-1.5 w-3/4 rounded-full" style={{ background: p.borderHeavy }} />
        <div className="h-1.5 w-1/2 rounded-full" style={{ background: p.borderDefault }} />
      </div>
    </div>
  );
}

/** One appearance choice: a miniature window drawn in that palette (split in two for Follow the sun). */
export function ThemeTile({ appearance, name, active, onSelect, testId, className }: ThemeTileProps) {
  return (
    <button
      type="button"
      data-testid={testId ?? `theme-option-${appearance}`}
      aria-pressed={active}
      onClick={onSelect}
      className={cn(
        "group flex flex-col gap-2 rounded-[var(--eh-radius-card)] border p-2 text-left transition-colors",
        className,
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        active ? "border-[var(--eh-text)]" : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
      )}
    >
      <div
        aria-hidden="true"
        className="flex h-[76px] overflow-hidden rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)]"
      >
        {appearance === "system" ? (
          <>
            <Window p={PALETTES.light} />
            <Window p={PALETTES.dark} />
          </>
        ) : (
          <Window p={PALETTES[appearance]} />
        )}
      </div>
      <div className="flex items-center justify-between gap-2 px-0.5">
        <span className="truncate text-list text-[var(--eh-text)]">{name}</span>
        {active && <Icon name="check" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />}
      </div>
    </button>
  );
}
