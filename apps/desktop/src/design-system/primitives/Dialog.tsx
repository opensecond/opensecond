import { Icon } from "./Icon.tsx";
import { useEffect, useEffectEvent, useId, useRef, type CSSProperties, type HTMLAttributes, type ReactNode } from "react";
import { cn } from "../utils/cn.ts";
import { DIALOG_SURFACE } from "./fieldLook.ts";
import { renderPortal } from "./useFloatingPosition.ts";

export interface DialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title?: ReactNode;
  description?: ReactNode;
  size?: "sm" | "md" | "lg";
  children: ReactNode;
  footer?: ReactNode;
  className?: string;
  "data-testid"?: string;
  /** Styles for the portaled root, e.g. theme variables the dialog can no longer inherit from its page. */
  style?: CSSProperties;
}

/** Dialog widths: sm 448, default 512, lg 672. */
const SIZE_CLASSES = {
  sm: "max-w-[448px]",
  md: "max-w-[512px]",
  lg: "max-w-[672px]",
} as const;

/**
 * Accessible modal dialog with Escape dismiss, backdrop dismiss, and focus restoration. Portaled into `document.body` and
 * marked no-drag: over a window drag region, macOS would otherwise take its clicks as window drags.
 */
export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  size = "md",
  children,
  footer,
  className,
  "data-testid": testId,
  style,
}: DialogProps) {
  const panelRef = useRef<HTMLDivElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const titleId = useId();
  const descId = useId();

  // Inline close handlers change on each keystroke. Only opening and closing
  // the dialog should move focus, while Escape must call the latest handler.
  const dismissOnEscape = useEffectEvent(() => onOpenChange(false));

  useEffect(() => {
    if (!open) return undefined;
    previousFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;

    const focusTimer = setTimeout(() => {
      const panel = panelRef.current;
      if (!panel || panel.contains(document.activeElement)) return;
      const firstFocusable = panel.querySelector<HTMLElement>(
        'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
      );
      (firstFocusable ?? panel).focus();
    }, 0);

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        dismissOnEscape();
        return;
      }
      if (e.key === "Tab" && panelRef.current) {
        const focusables = Array.from(
          panelRef.current.querySelectorAll<HTMLElement>(
            'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
          ),
        );
        if (focusables.length === 0) return;
        const first = focusables[0]!;
        const last = focusables[focusables.length - 1]!;
        if (e.shiftKey && document.activeElement === first) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => {
      clearTimeout(focusTimer);
      window.removeEventListener("keydown", onKeyDown);
      previousFocusRef.current?.focus();
    };
  }, [open]);

  if (!open) return null;

  return renderPortal(
    <div style={style} className="eh-no-drag fixed inset-0 z-50 flex items-center justify-center p-4">
      <div aria-hidden="true" onClick={() => onOpenChange(false)} className="fixed inset-0 bg-[var(--eh-overlay)]" />
      <div
        ref={panelRef}
        role="dialog"
        data-testid={testId}
        aria-modal="true"
        aria-labelledby={title ? titleId : undefined}
        aria-describedby={description ? descId : undefined}
        tabIndex={-1}
        className={cn(
          "relative z-10 flex w-full flex-col overflow-hidden focus:outline-none",
          DIALOG_SURFACE,
          SIZE_CLASSES[size],
          className,
        )}
      >
        {(title || description) && (
          <div className="flex items-start justify-between gap-4 px-6 pt-6 pb-2">
            <div className="flex min-w-0 flex-col gap-1">
              {title && (
                <h2 id={titleId} className="text-section-title font-semibold tracking-[-0.015em] text-[var(--eh-text)]">
                  {title}
                </h2>
              )}
              {description && (
                <p id={descId} className="text-list text-[var(--eh-text-muted)]">
                  {description}
                </p>
              )}
            </div>
            <button
              type="button"
              aria-label="Close dialog"
              onClick={() => onOpenChange(false)}
              className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-[var(--eh-text-faint)] transition-colors hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
            >
              <Icon name="x" className="h-4 w-4" aria-hidden="true" />
            </button>
          </div>
        )}
        <div className="max-h-[72vh] overflow-y-auto px-6 py-4">{children}</div>
        {footer && <div className="flex items-center justify-end gap-2 px-6 pt-2 pb-6">{footer}</div>}
      </div>
    </div>,
  );
}

export function DialogBody({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("flex flex-col gap-3", className)} {...rest} />;
}
