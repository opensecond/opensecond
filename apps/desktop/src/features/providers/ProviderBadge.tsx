import type { ProviderInstance } from "@/api/types.ts";
import { cn } from "@/design-system/index.ts";
import { badgeColors } from "./providerModel.ts";

export interface ProviderBadgeProps {
  instance: Pick<ProviderInstance, "initials" | "accent" | "label">;
  /** `xs`: no size of its own, for a mark's corner (its stylesheet sizes it). */
  size?: "xs" | "sm" | "md";
  /** Its fill and ink when the picker gives it one (an instance with no accent of its own); else its accent's. */
  colors?: { backgroundColor: string; color: string } | null;
  className?: string;
}

/** An instance's initials on its accent colour (black or white text by contrast), or on the neutral control fill when it has none. */
export function ProviderBadge({ instance, size = "sm", colors: given, className }: ProviderBadgeProps) {
  const colors = given ?? badgeColors(instance.accent);
  return (
    <span
      data-testid="provider-badge"
      title={instance.label}
      style={colors ?? undefined}
      className={cn(
        "inline-flex shrink-0 items-center justify-center font-semibold",
        size === "md" && "h-8 w-8 rounded-[var(--eh-radius-md)] text-caption",
        size === "sm" && "h-4 rounded-[4px] px-1 text-micro leading-none",
        !colors && "bg-[var(--eh-control-fill)] text-[var(--eh-text-secondary)]",
        className,
      )}
    >
      {instance.initials}
    </span>
  );
}
