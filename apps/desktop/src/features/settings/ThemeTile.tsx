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
        "group block rounded-[16px] border p-1.5 text-left transition-colors",
        className,
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        active
          ? "border-[var(--eh-text)] shadow-[inset_0_0_0_1px_var(--eh-text)]"
          : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
      )}
    >
      <div aria-hidden="true" className="flex h-[88px] overflow-hidden rounded-[11px]">
        {appearance === "system" ? (
          <>
            <CottageVignette mode="morning" crop="middle" className="min-w-0 flex-1" />
            <CottageVignette mode="evening" crop="middle" className="min-w-0 flex-1" />
          </>
        ) : (
          <CottageVignette mode={appearance === "dark" ? "evening" : "morning"} crop="middle" />
        )}
      </div>
      <div className="flex items-center justify-between gap-2 px-2 pt-2 pb-1">
        <span className="truncate text-body font-medium text-[var(--eh-text)]">{name}</span>
        {active && <Icon name="check" className="h-4 w-4 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />}
      </div>
    </button>
  );
}
