import { BotIconMark, TEAMMATE_CAST, castTileBackground, cn } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { MAIN_AGENT_ID } from "@/features/shell/sidebarRooms.ts";

export interface AgentEmblemProps {
  /** The Agent's id (`main` for the person's assistant). */
  id: string;
  /** Its name, for stable role resolution. */
  name: string;
  size?: number;
  /** It is running a live turn now: a thin neutral ring breathes around it (still under reduced motion). */
  active?: boolean;
  /**
   * It sits in an overlapping stack: a 2px cutout in the surface colour keeps each circle crisp against the next. Stacked
   * emblems take no ring of their own, so rings never cross inside the overlap.
   */
  cutout?: boolean;
  className?: string;
}

/** An Agent's compact emblem: its official character icon on a soft tinted disc. */
export function AgentEmblem({ id, name, size = 18, active = false, cutout = false, className }: AgentEmblemProps) {
  const role = castRoleFor(id === MAIN_AGENT_ID ? { id, name, principal: "owner" } : { id, name });
  const ring = active && !cutout;
  return (
    <span
      data-testid={`agent-emblem-${id}`}
      data-role={role}
      data-hairstyle={TEAMMATE_CAST[role].style}
      data-active={active ? "true" : undefined}
      data-cutout={cutout ? "true" : undefined}
      style={{ width: size, height: size, background: castTileBackground(role) }}
      className={cn(
        "relative inline-flex shrink-0 items-center justify-center rounded-full",
        cutout && "ring-2 ring-[var(--eh-bg)]",
        className,
      )}
    >
      {ring && (
        <span aria-hidden="true" data-slot="agent-ring" className="eh-agent-ring pointer-events-none absolute -inset-[3px] rounded-full" />
      )}
      <BotIconMark role={role} size={Math.round(size * 0.9)} />
    </span>
  );
}
