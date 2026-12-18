import { Icon } from "./Icon.tsx";
import { useEffect, useId, useRef, type ReactNode } from "react";
import { cn } from "../utils/cn.ts";
import { renderPortal } from "./useFloatingPosition.ts";

export interface DrawerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  side?: "left" | "right";
  title?: ReactNode;
  subtitle?: ReactNode;
  widthPx?: number;
  children: ReactNode;
  footer?: ReactNode;
  className?: string;
}

/** Accessible slide-over side drawer for secondary detail views and inspectors, portaled clear of window drag regions. */
export function Drawer({ open, onOpenChange, side = "right", title, subtitle, widthPx = 420, children, footer, className }: DrawerProps) {
  const titleId = useId();
  const panelRef = useRef<HTMLDivElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (!open) return undefined;
    previousFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const timer = setTimeout(() => panelRef.current?.focus(), 0);
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onOpenChange(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("keydown", onKeyDown);
      previousFocusRef.current?.focus();
    };
  }, [open, onOpenChange]);

  if (!open) return null;

  return renderPortal(
    <div className="eh-no-drag fixed inset-0 z-50 flex">
      <div aria-hidden="true" onClick={() => onOpenChange(false)} className="fixed inset-0 bg-[var(--eh-overlay)]" />
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={title ? titleId : undefined}
        tabIndex={-1}
        style={{ width: `min(100vw, ${widthPx}px)` }}
        className={cn(
          "eh-overlay-surface relative z-10 flex h-full flex-col border-[var(--eh-border)] bg-[var(--eh-surface-popover)] text-[var(--eh-text)] shadow-[var(--eh-shadow-lg)] focus:outline-none",
          side === "right" ? "ml-auto border-l" : "mr-auto border-r",
          className,
        )}
      >
        <div className="flex items-start justify-between gap-3 border-b border-[var(--eh-border-subtle)] px-5 py-4">
          <div className="flex min-w-0 flex-col gap-0.5">
            {title && (
              <h2 id={titleId} className="truncate text-section-title font-semibold text-[var(--eh-text)]">
                {title}
              </h2>
            )}
            {subtitle && <p className="truncate text-caption text-[var(--eh-text-muted)]">{subtitle}</p>}
          </div>
          <button
            type="button"
            aria-label="Close drawer"
            onClick={() => onOpenChange(false)}
            className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-[var(--eh-text-faint)] transition-colors hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
          >
            <Icon name="x" className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
        <div className="flex-1 overflow-y-auto px-5 py-4">{children}</div>
        {footer && <div className="flex items-center justify-end gap-2 border-t border-[var(--eh-border-subtle)] px-5 py-3">{footer}</div>}
      </div>
    </div>,
  );
}
