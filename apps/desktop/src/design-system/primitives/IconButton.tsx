import type { ButtonHTMLAttributes, ReactNode, Ref } from "react";
import { cn } from "../utils/cn.ts";
import { Tooltip } from "./Tooltip.tsx";

export type IconButtonVariant = "ghost" | "secondary" | "primary" | "subtle";
export type IconButtonSize = "sm" | "md" | "lg";

export interface IconButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "aria-label" | "children"> {
  "aria-label": string;
  icon: ReactNode;
  variant?: IconButtonVariant;
  size?: IconButtonSize;
  tooltip?: string;
  shortcut?: string;
  active?: boolean;
  ref?: Ref<HTMLButtonElement>;
}

const VARIANT_CLASSES: Record<IconButtonVariant, string> = {
  ghost:
    "bg-transparent text-[var(--eh-text-muted)] border border-transparent hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)] active:bg-[var(--eh-control-fill-hover)]",
  secondary:
    "bg-[var(--eh-control-fill)] text-[var(--eh-text)] border border-transparent hover:bg-[var(--eh-control-fill-hover)] active:bg-[var(--eh-control-active)]",
  subtle: "bg-[var(--eh-selected-bg)] text-[var(--eh-text)] border border-transparent hover:bg-[var(--eh-control-fill-hover)]",
  primary: "bg-[var(--eh-cta)] text-[var(--eh-cta-fg)] border border-transparent hover:bg-[var(--eh-cta-hover)]",
};

/** Icon trio: round 28 / 32 / 36 targets, shadowless. */
const SIZE_CLASSES: Record<IconButtonSize, string> = {
  sm: "h-7 w-7 rounded-full",
  md: "h-8 w-8 rounded-full",
  lg: "h-9 w-9 rounded-full",
};

/** Square icon action button requiring an accessible `aria-label` and optional tooltip. */
export function IconButton({
  icon,
  variant = "ghost",
  size = "md",
  tooltip,
  shortcut,
  active = false,
  className,
  disabled = false,
  type = "button",
  ref,
  ...rest
}: IconButtonProps) {
  const button = (
    <button
      ref={ref}
      type={type}
      disabled={disabled}
      aria-pressed={active || undefined}
      className={cn(
        "inline-flex shrink-0 select-none items-center justify-center transition-[background-color,color,border-color,transform] duration-120",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
        "disabled:pointer-events-none disabled:opacity-40",
        VARIANT_CLASSES[variant],
        active && variant === "ghost" && "bg-[var(--eh-selected-bg)] text-[var(--eh-text)]",
        SIZE_CLASSES[size],
        className,
      )}
      {...rest}
    >
      {icon}
    </button>
  );

  if (!tooltip) return button;
  return (
    <Tooltip content={tooltip} shortcut={shortcut}>
      {button}
    </Tooltip>
  );
}
