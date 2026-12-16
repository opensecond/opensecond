import { LivingEmberMark, cn } from "@/design-system/index.ts";
import { MAIN_AGENT_ID } from "@/features/shell/sidebarRooms.ts";
import { agentInitials } from "./liveAgents.ts";

export interface AgentEmblemProps {
  /** The Agent's id (`main` for the person's assistant). */
  id: string;
  /** Its name, for its initials. */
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

/** An Agent's compact monochrome emblem: the assistant's mark, or another Agent's initials on a quiet disc. */
export function AgentEmblem({ id, name, size = 18, active = false, cutout = false, className }: AgentEmblemProps) {
  const initials = agentInitials(name);
  const ring = active && !cutout;
  // Two letters sit a size smaller than one, so both stay crisp inside an 18px to 26px disc.
  const fontSize = initials.length > 1 ? Math.max(7.5, Math.round(size * 0.38 * 2) / 2) : Math.max(9, Math.round(size * 0.5));
  return (
    <span
      data-testid={`agent-emblem-${id}`}
      data-active={active ? "true" : undefined}
      data-cutout={cutout ? "true" : undefined}
      style={{ width: size, height: size }}
      className={cn(
        "relative inline-flex shrink-0 items-center justify-center",
        cutout && "rounded-full bg-[var(--eh-surface)] ring-2 ring-[var(--eh-surface)]",
        className,
      )}
    >
      {ring && (
        <span aria-hidden="true" data-slot="agent-ring" className="eh-agent-ring pointer-events-none absolute -inset-[3px] rounded-full" />
      )}
      {id === MAIN_AGENT_ID ? (
        <LivingEmberMark size={size} state="idle" />
      ) : (
        <span
          aria-hidden="true"
          data-slot="agent-initials"
          style={{ width: size, height: size, fontSize, letterSpacing: initials.length > 1 ? "-0.02em" : undefined }}
          className="inline-flex items-center justify-center rounded-full bg-[var(--eh-control-fill)] leading-none font-semibold text-[var(--eh-text-secondary)] tabular-nums"
        >
          {initials}
        </span>
      )}
    </span>
  );
}
