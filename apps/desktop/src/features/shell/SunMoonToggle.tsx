import { Icon, cn, useTheme } from "@/design-system/index.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/**
 * Morning or Evening, one tap: the knob is the sun's disc and it moves between the sun and the moon. A switch that keeps
 * one name ("Evening") and changes its state. Picking a side stops following the sun; Settings › Appearance brings it back.
 */
export function SunMoonToggle({ className }: { className?: string }) {
  const store = useWorkspaceStoreApi();
  const { scheme, setAppearance } = useTheme();
  const evening = scheme === "dark";
  const next = evening ? "light" : "dark";

  return (
    <button
      type="button"
      role="switch"
      aria-checked={evening}
      aria-label="Evening"
      title={evening ? "Evening · switch to Morning" : "Morning · switch to Evening"}
      data-testid="header-theme-toggle"
      onClick={() => {
        setAppearance(next);
        fireAndForget(store.getState().syncThemeToServer({ appearance: next }));
      }}
      className={cn(
        "eh-theme-toggle relative inline-grid h-9 w-16 shrink-0 grid-cols-2 items-center justify-items-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-sidebar-bg)] px-[3px] text-[var(--eh-text-muted)] transition-colors duration-150",
        "hover:border-[var(--eh-border-heavy)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        className,
      )}
    >
      <span
        aria-hidden="true"
        className={cn(
          "absolute top-[3px] left-[3px] h-7 w-7 rounded-full bg-[var(--eh-sun)] transition-transform duration-300 ease-[var(--eh-ease)]",
          evening && "translate-x-7",
        )}
      />
      <Icon name="sun" aria-hidden="true" className={cn("relative h-4 w-4", !evening && "text-[var(--eh-sun-ink)]")} />
      <Icon name="moon" aria-hidden="true" className={cn("relative h-4 w-4", evening && "text-[var(--eh-sun-ink)]")} />
    </button>
  );
}
