import { cn } from "../utils/cn.ts";

export interface SkeletonProps {
  variant?: "text" | "circle" | "rect";
  width?: string | number;
  height?: string | number;
  className?: string;
}

/** Shimmer loading placeholder respecting `prefers-reduced-motion`. */
export function Skeleton({ variant = "text", width, height, className }: SkeletonProps) {
  const defaultClass =
    variant === "circle"
      ? "h-8 w-8 rounded-full"
      : variant === "rect"
        ? "h-20 w-full rounded-[10px]"
        : "h-3.5 w-full rounded-[var(--eh-radius-sm)]";

  return (
    <div
      aria-hidden="true"
      style={{ width, height }}
      className={cn("eh-skeleton-animate border border-[var(--eh-border-subtle)] bg-[var(--eh-control-fill)]", defaultClass, className)}
    />
  );
}
