import type { HTMLAttributes, Ref } from "react";
import { cn } from "../utils/cn.ts";

export type SurfaceElevation = "canvas" | "base" | "raised" | "popover";
export type SurfaceRadius = "none" | "sm" | "md" | "lg";
export type SurfacePadding = "none" | "sm" | "md" | "lg";

export interface SurfaceProps extends HTMLAttributes<HTMLDivElement> {
  elevation?: SurfaceElevation;
  bordered?: boolean;
  radius?: SurfaceRadius;
  padding?: SurfacePadding;
  ref?: Ref<HTMLDivElement>;
}

const ELEVATION_CLASSES: Record<SurfaceElevation, string> = {
  canvas: "bg-[var(--eh-bg)]",
  base: "bg-[var(--eh-bg)]",
  raised: "bg-[var(--eh-surface-raised)] shadow-[inset_0_1px_0_var(--eh-inner-highlight)]",
  popover: "bg-[var(--eh-surface-popover)] shadow-[var(--eh-shadow-md)]",
};

const RADIUS_CLASSES: Record<SurfaceRadius, string> = {
  none: "rounded-none",
  sm: "rounded-[8px]",
  md: "rounded-[12px]",
  lg: "rounded-[16px]",
};

const PADDING_CLASSES: Record<SurfacePadding, string> = {
  none: "p-0",
  sm: "p-3",
  md: "p-4",
  lg: "p-5",
};

/** Foundational container surface bound to semantic background elevations and borders. */
export function Surface({ elevation = "base", bordered = true, radius = "md", padding = "md", className, ref, ...rest }: SurfaceProps) {
  return (
    <div
      ref={ref}
      className={cn(
        "text-[var(--eh-text)]",
        ELEVATION_CLASSES[elevation],
        bordered && "border border-[var(--eh-border-subtle)]",
        RADIUS_CLASSES[radius],
        PADDING_CLASSES[padding],
        className,
      )}
      {...rest}
    />
  );
}
