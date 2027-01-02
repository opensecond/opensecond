import { Icon } from "./Icon.tsx";
import type { ButtonHTMLAttributes, ReactNode, Ref } from "react";
import { cn } from "../utils/cn.ts";

export type ButtonVariant = "primary" | "yes" | "secondary" | "outline" | "ghost" | "danger" | "danger-outline" | "subtle" | "link";
export type ButtonSize = "sm" | "md" | "lg";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  loading?: boolean;
  iconLeft?: ReactNode;
  iconRight?: ReactNode;
  shortcut?: string;
  fullWidth?: boolean;
  ref?: Ref<HTMLButtonElement>;
}

/**
 * Pill buttons from the canvas Button. `primary` is the one loud action per view, in the ink; `yes` is the sun, kept for
 * saying yes to something that waits on you (send, pay, approve); `secondary` is a hairline
 * outline; `outline` and `ghost` stay quiet; `danger` is reserved for destruction.
 */
const VARIANT_CLASSES: Record<ButtonVariant, string> = {
  primary: "eh-primary bg-[var(--eh-cta)] text-[var(--eh-cta-fg)] border border-transparent hover:opacity-88",
  yes: "bg-[var(--eh-sun)] text-[var(--eh-sun-ink)] border border-transparent hover:bg-[var(--eh-sun-hover)] active:brightness-95",
  secondary:
    "bg-transparent text-[var(--eh-text)] border border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)] active:bg-[var(--eh-control-fill)]",
  outline:
    "bg-transparent text-[var(--eh-text)] border border-[var(--eh-border)] hover:bg-[var(--eh-nav-hover)] hover:border-[var(--eh-border-heavy)]",
  subtle:
    "bg-[var(--eh-selected-bg)] text-[var(--eh-text)] border border-transparent hover:bg-[var(--eh-control-fill-hover)] active:bg-[var(--eh-control-active)]",
  ghost:
    "bg-transparent text-[var(--eh-text-faint)] border border-transparent hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)] active:bg-[var(--eh-control-fill-hover)]",
  danger: "bg-[var(--eh-danger)] text-[var(--eh-on-status)] border border-transparent hover:brightness-95 active:brightness-90",
  "danger-outline": "bg-transparent text-[var(--eh-danger-text)] border border-[var(--eh-danger)]/45 hover:bg-[var(--eh-danger-soft)]",
  link: "h-auto! px-0! bg-transparent text-[var(--eh-text)] border border-transparent underline-offset-4 hover:underline",
};

/** Pill controls: 28 / 32 (density-aware) and the canvas 40px with 13px semibold. */
const SIZE_CLASSES: Record<ButtonSize, string> = {
  sm: "h-[var(--eh-control-h-sm)] px-3 text-caption gap-1.5",
  md: "h-[var(--eh-control-h-md)] px-3.5 text-list gap-2",
  lg: "h-10 px-[18px] text-row gap-2",
};

/** Accessible button primitive synced to theme tokens with optional keyboard shortcut badge. */
export function Button({
  variant = "secondary",
  size = "md",
  loading = false,
  disabled = false,
  iconLeft,
  iconRight,
  shortcut,
  fullWidth = false,
  type = "button",
  className,
  children,
  ref,
  ...rest
}: ButtonProps) {
  const isDisabled = disabled || loading;

  return (
    <button
      ref={ref}
      type={type}
      disabled={isDisabled}
      aria-busy={loading || undefined}
      className={cn(
        "inline-flex select-none items-center justify-center rounded-[var(--eh-radius-pill)] font-semibold tracking-[0.01em] transition-[background-color,border-color,color,filter,opacity] duration-120 ease-out",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        "disabled:pointer-events-none disabled:opacity-45",
        VARIANT_CLASSES[variant],
        SIZE_CLASSES[size],
        fullWidth && "w-full",
        className,
      )}
      {...rest}
    >
      {loading ? <Icon name="loader" className="h-3.5 w-3.5 shrink-0 animate-spin" aria-hidden="true" /> : iconLeft}
      {children !== undefined && children !== null && <span className="truncate">{children}</span>}
      {!loading && iconRight}
      {shortcut && (
        <kbd
          aria-hidden="true"
          className={cn(
            "ml-0.5 inline-flex h-5 items-center rounded-[4px] px-1.5 text-micro font-medium leading-none",
            variant === "primary" || variant === "yes" || variant === "danger"
              ? "border border-current/20 bg-current/10 text-current"
              : "border border-[var(--eh-border)] bg-[var(--eh-card-bg)] text-[var(--eh-text-faint)]",
          )}
        >
          {shortcut}
        </kbd>
      )}
    </button>
  );
}
