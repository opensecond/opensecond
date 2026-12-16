import type { ReactNode } from "react";

export interface ItemRowProps {
  icon: ReactNode;
  title: string;
  detail?: string;
  /** What sits on the right: a Button, a status, or both. */
  action?: ReactNode;
  /** Opens under the row (an inline form). */
  children?: ReactNode;
  testId?: string;
}

/** Canvas List Row (divided): an item with its mark, a line of detail, and its action on the right. */
export function ItemRow({ icon, title, detail, action, children, testId }: ItemRowProps) {
  return (
    <div data-testid={testId} className="border-t border-[var(--eh-border-subtle)] py-3.5">
      <div className="flex items-center gap-3">
        {icon}
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="truncate text-body-lg text-[var(--eh-text)]">{title}</span>
          {detail && <span className="text-caption text-[var(--eh-text-faint)]">{detail}</span>}
        </span>
        {action && <span className="flex shrink-0 items-center gap-3">{action}</span>}
      </div>
      {children}
    </div>
  );
}
