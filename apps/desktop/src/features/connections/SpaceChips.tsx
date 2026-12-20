import type { SpaceView } from "@/api/types.ts";
import { cn } from "@/design-system/index.ts";

export interface SpaceChipsProps {
  spaces: readonly SpaceView[];
  selected: readonly number[];
  onToggle: (spaceId: number) => void;
  /** Shows an "All spaces" chip at the start when provided. */
  allSpaces?: {
    active: boolean;
    onSelect: () => void;
    testId?: string;
  };
  disabled?: boolean;
  label?: string;
  testId?: string;
  chipTestIdPrefix?: string;
  className?: string;
}

const chipClass = (active: boolean) =>
  cn(
    "rounded-full border px-3 py-1 text-caption transition-colors",
    active
      ? "border-[var(--eh-text)] bg-[var(--eh-text)] font-semibold text-[var(--eh-bg)]"
      : "border-[var(--eh-border)] text-[var(--eh-text-muted)] hover:border-[var(--eh-border-heavy)]",
  );

/** Shared monochrome Space selector chip strip used across Connections and engine sign-in. */
export function SpaceChips({
  spaces,
  selected,
  onToggle,
  allSpaces,
  disabled,
  label,
  testId,
  chipTestIdPrefix,
  className,
}: SpaceChipsProps) {
  if (spaces.length === 0 && !allSpaces) return null;
  return (
    <div className={cn("flex flex-col gap-1.5", className)}>
      {label && <span className="text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">{label}</span>}
      <div data-testid={testId} className="flex flex-wrap gap-1.5">
        {allSpaces && (
          <button
            type="button"
            data-testid={allSpaces.testId}
            aria-pressed={allSpaces.active}
            disabled={disabled}
            onClick={allSpaces.onSelect}
            className={chipClass(allSpaces.active)}
          >
            All spaces
          </button>
        )}
        {spaces.map((space) => {
          const active = !(allSpaces?.active ?? false) && selected.includes(space.id);
          return (
            <button
              key={space.id}
              type="button"
              data-testid={chipTestIdPrefix ? `${chipTestIdPrefix}-${space.id}` : undefined}
              aria-pressed={active}
              disabled={disabled}
              onClick={() => onToggle(space.id)}
              className={chipClass(active)}
            >
              {space.name}
            </button>
          );
        })}
      </div>
    </div>
  );
}
