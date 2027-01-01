import type { ReactNode } from "react";
import { cn } from "../utils/cn.ts";
import { Icon, type IconName } from "./Icon.tsx";

export interface WorkHeaderTabOption<T extends string = string> {
  readonly id: T;
  readonly label: ReactNode;
  readonly count?: number;
  readonly testId?: string;
}

export interface WorkHeaderProps<T extends string = string> {
  title?: ReactNode;
  icon?: IconName;
  subtitle?: ReactNode;
  tabs?: readonly WorkHeaderTabOption<T>[];
  active?: T | null;
  onTabChange?: (next: T) => void;
  tabListLabel?: string;
  tabTestId?: string;
  action?: ReactNode;
  trailing?: ReactNode;
  testId?: string;
  className?: string;
}

/**
 * Pure generic 60px page header primitive with optional icon, title, pill tab strip, and right-aligned actions.
 * Keeps zero dependency on app state or feature CSS so both Core and extensions can compose it cleanly.
 */
export function WorkHeader<T extends string = string>({
  title = "Work",
  icon = "target",
  subtitle,
  tabs,
  active = null,
  onTabChange,
  tabListLabel = "Sections",
  tabTestId = "work-tab",
  action,
  trailing,
  testId = "work-header",
  className,
}: WorkHeaderProps<T>) {
  return (
    <header
      data-testid={testId}
      className={cn(
        "eh-drag-region relative z-20 flex h-[60px] shrink-0 select-none items-center gap-3.5 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] pr-5 pl-7",
        className,
      )}
    >
      <div className="eh-no-drag flex min-w-0 items-center gap-2 whitespace-nowrap text-body-lg">
        {icon && (
          <span aria-hidden="true" className="grid place-items-center text-[var(--eh-text-muted)]">
            <Icon name={icon} className="h-4 w-4" />
          </span>
        )}
        {title && <b className="text-header font-semibold tracking-[-0.015em] text-[var(--eh-text)]">{title}</b>}
        {subtitle && <span className="truncate text-row text-[var(--eh-text-faint)]">{subtitle}</span>}
      </div>

      {tabs && tabs.length > 0 && (
        <div
          role="tablist"
          aria-label={tabListLabel}
          data-testid={tabTestId}
          className="eh-no-drag ml-4 flex h-9 items-center rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-[3px]"
        >
          {tabs.map((option) => {
            const selected = active === option.id;
            return (
              <button
                key={option.id}
                type="button"
                role="tab"
                aria-selected={selected}
                data-testid={option.testId ?? `${tabTestId}-${option.id}`}
                onClick={() => onTabChange?.(option.id)}
                className={cn(
                  "flex h-full items-center gap-1.5 rounded-full px-3.5 text-tab whitespace-nowrap transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
                  selected
                    ? "bg-[var(--eh-card-bg)] font-semibold text-[var(--eh-text)] shadow-[0_0_0_1px_var(--eh-border)]"
                    : "font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
                )}
              >
                {option.label}
                {option.count !== undefined && (
                  <span className="text-caption text-[var(--eh-text-faint)] tabular-nums">{option.count}</span>
                )}
              </button>
            );
          })}
        </div>
      )}

      <span className="flex-1" />

      {(action || trailing) && (
        <div className="eh-no-drag flex shrink-0 items-center gap-2.5">
          {action}
          {trailing}
        </div>
      )}
    </header>
  );
}
