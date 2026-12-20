import type { HTMLAttributes, Ref } from "react";
import { cn } from "../utils/cn.ts";

export interface CardProps extends HTMLAttributes<HTMLDivElement> {
  interactive?: boolean;
  elevated?: boolean;
  ref?: Ref<HTMLDivElement>;
}

/** Plane 1 r12 card: the raised step, a crisp hairline, a top inner highlight and a soft lift. */
export function Card({ interactive = false, elevated = false, className, ref, ...rest }: CardProps) {
  return (
    <div
      ref={ref}
      className={cn(
        "rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] text-[var(--eh-text)] eh-plane-1",
        elevated ? "bg-[var(--eh-surface-popover)]" : "bg-[var(--eh-card-bg)]",
        interactive && "transition-[border-color,background-color] duration-150 hover:border-[var(--eh-border-heavy)]",
        className,
      )}
      {...rest}
    />
  );
}

export function CardHeader({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn("flex items-start justify-between gap-3 px-[var(--eh-card-pad)] pt-[var(--eh-card-pad)] pb-2", className)}
      {...rest}
    />
  );
}

export function CardTitle({ className, ...rest }: HTMLAttributes<HTMLHeadingElement>) {
  return <h3 className={cn("text-body font-semibold tracking-[-0.015em] text-[var(--eh-text)]", className)} {...rest} />;
}

export function CardDescription({ className, ...rest }: HTMLAttributes<HTMLParagraphElement>) {
  return <p className={cn("text-caption text-[var(--eh-text-muted)]", className)} {...rest} />;
}

export function CardBody({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("px-[var(--eh-card-pad)] py-3", className)} {...rest} />;
}

export function CardFooter({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn(
        "flex items-center justify-end gap-2 border-t border-[var(--eh-border-subtle)] px-[var(--eh-card-pad)] py-3",
        className,
      )}
      {...rest}
    />
  );
}
