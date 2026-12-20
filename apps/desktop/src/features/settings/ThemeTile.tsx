import { APPEARANCE_LABELS, Icon, cn, type Appearance } from "@/design-system/index.ts";
import { CottageVignette } from "@/features/onboarding/WarmScene.tsx";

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

/** One appearance choice: the cottage in that light (half Morning, half Evening for Follow the sun). */
export function ThemeTile({ appearance, name, active, onSelect, testId, className }: ThemeTileProps) {
  return (
    <button
      type="button"
      data-testid={testId ?? `theme-option-${appearance}`}
      aria-pressed={active}
      onClick={onSelect}
      className={cn(
        "group flex flex-col gap-2 rounded-[var(--eh-radius-card)] border p-1.5 text-left transition-colors",
        className,
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        active ? "border-[var(--eh-text)] shadow-[var(--eh-shadow-xs)]" : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
      )}
    >
      <div aria-hidden="true" className="flex h-[112px] overflow-hidden rounded-[calc(var(--eh-radius-card)-4px)]">
        {appearance === "system" ? (
          <>
            <CottageVignette mode="morning" className="min-w-0 flex-1" />
            <CottageVignette mode="evening" className="min-w-0 flex-1" />
          </>
        ) : (
          <CottageVignette mode={appearance === "dark" ? "evening" : "morning"} />
        )}
      </div>
      <div className="flex items-center justify-between gap-2 px-1.5 pb-1">
        <span className="truncate text-list font-medium text-[var(--eh-text)]">{name}</span>
        {active && <Icon name="check" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />}
      </div>
    </button>
  );
}
